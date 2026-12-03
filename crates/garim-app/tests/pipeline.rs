// SPDX-License-Identifier: GPL-3.0-or-later
//! The pipeline on fakes: whatever the camera, the detector, the cover or
//! the virtual camera does, a face is covered in the frame it was found in,
//! and every failure ends in the neutral frame (ADR-0004).

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(
    dead_code,
    reason = "the allocation test binary reads what this one does not"
)]
mod support;

use std::sync::mpsc;
use std::time::{Duration, Instant};

use garim_app::pipeline::Status;
use garim_app::pipeline::{InferenceState, Limits, Pipeline, Preview};
use garim_app::platform::{self, LoopThread, RaiseStep, Raised, ThreadClass};
use garim_app::view_model::{Liveness, STALE_AFTER, StatusClock, liveness};
use garim_capture::fake::{FakeCapture, open_fake};
use garim_core::{
    CaptureErrorKind, FaceLostSetting, Fallback, FrameSize, PolicyConfig, PolicyOutput, Recovery,
    Stage, StageError, WholeFrameFill,
};
use garim_vcam::fake::{FakeDriver, Sent};
use garim_vcam::{SessionState, VirtualCamera as _};
use support::*;

fn covered(sent: &Sent, n: u32, face: garim_core::PixelRect) -> bool {
    sent.policy == PolicyOutput::Covered
        && sent.fallback.is_none()
        && frame_number(&sent.bytes) == Some(n)
        && bare_pixels(sent, n, face) == 0
}

fn whole_frame() -> garim_core::PixelRect {
    garim_core::PixelRect {
        x: 0,
        y: 0,
        width: WIDTH,
        height: HEIGHT,
    }
}

fn moving(n: u32) -> garim_core::PixelRect {
    rect(30 + 6 * n as i32, 30, 12)
}

const TIMEOUT: StageError = StageError::capture(CaptureErrorKind::Timeout);

#[test]
fn start_up_sends_one_neutral_frame_first() {
    let mut harness = Setup::default().start();
    assert!(is_neutral(&harness.next()));
    let sent = harness.send(1, 0);
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    let status = harness.wait_status(|status| status.sent == 2);
    assert_eq!(status.neutral_sent, 1);
}

#[test]
fn start_up_before_the_first_plan_sends_nothing_or_neutral() {
    let mut harness = Setup {
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    for _ in 0..3 {
        assert!(is_neutral(&harness.next()));
    }
}

#[test]
fn a_detected_face_is_covered_in_the_frame_it_was_detected_in() {
    let mut harness = Setup::default().start();
    harness.next();
    let sent = harness.send(1, 0);
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    assert!(filled(&sent, face_a(), COLOUR));
    // Outside the cover the picture passes: only the face is covered.
    assert_eq!(bare_pixels(&sent, 1, rect(4, 4, 8)), 64);
}

#[test]
fn a_face_moving_half_its_width_per_100ms_stays_covered_on_every_output_frame() {
    let mut harness = Setup {
        detect: script(|n| one(moving(n))),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=10 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(covered(&sent, n, moving(n)), "frame {n}: {sent:?}");
    }
}

#[test]
fn output_never_composes_a_frame_with_another_frames_plan() {
    // A slow sender: the cover holds frame 1 while frames 2 to 6 are
    // detected, so pairs 2 to 5 are displaced in the mailbox.
    let mut harness = Setup {
        detect: script(|n| one(moving(n))),
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 100);
    harness.cover.wait_held(1);
    for n in 2..=6 {
        harness.deliver(n, 100 * u64::from(n));
        harness.detector.wait_frame(n);
        // Pair n displaces pair n - 1, which frees a pool slot for frame
        // n + 1 (three slots: the cover's frame, the mailbox's, this one).
        if n >= 3 {
            let displaced = u64::from(n) - 2;
            harness.wait_status(|status| status.dropped_pairs == displaced);
        }
    }
    assert_eq!(harness.capture.as_ref().unwrap().dropped_frames(), 0);
    harness.cover.release();
    for expected in [1, 6] {
        let sent = harness.next();
        assert_eq!(frame_number(&sent.bytes), Some(expected));
        assert!(covered(&sent, expected, moving(expected)), "{sent:?}");
        assert!(filled(&sent, moving(expected), COLOUR));
    }
}

#[test]
fn an_unplugged_camera_is_neutral_on_the_next_send_without_the_watchdog() {
    let mut harness = Setup::default().start();
    harness.next();
    assert!(covered(&harness.send(1, 0), 1, face_a()));
    let unplugged = StageError::capture(CaptureErrorKind::NotFound);
    harness.fail(unplugged);
    assert!(is_neutral(&harness.next()));
    let status =
        harness.wait_status(|status| status.sent == 3 && status.capture == Some(unplugged));
    assert_eq!(status.capture, Some(unplugged));
    assert_eq!(status.inference, InferenceState::Running);
}

#[test]
fn a_capture_timeout_sends_neutral() {
    let mut harness = Setup {
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    // Nothing more is delivered: the camera's silence times out.
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.capture == Some(TIMEOUT));
    assert_ne!(status.inference, InferenceState::Unavailable);
}

#[test]
fn a_device_switch_forgets_faces_and_starts_up_again() {
    let other_device = FrameSize::new(WIDTH, HEIGHT + 4).unwrap();
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 2 => one(face_a()),
            3 => NOTHING,
            _ => one(face_b()),
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(covered(&harness.send(1, 0), 1, face_a()));
    assert!(covered(&harness.send(2, 100), 2, face_a()));
    // In the old generation face A would be held; in the new one it is
    // forgotten, and a frame with no face is start-up.
    harness.deliver_from(3, 200, other_device);
    let sent = harness.next();
    assert!(is_neutral(&sent));
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy));
    harness.deliver_from(4, 300, other_device);
    let sent = harness.next();
    assert!(covered(&sent, 4, face_b()), "{sent:?}");
    assert_eq!(bare_pixels(&sent, 4, face_a()), 144, "face A was forgotten");
}

#[test]
fn a_frame_of_another_size_sends_neutral() {
    let small = FrameSize::new(64, 36).unwrap();
    let mut harness = Setup {
        capture_size: small,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver_from(1, 0, small);
    let sent = harness.next();
    assert!(is_neutral(&sent));
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy));
    assert_eq!(
        harness.detector.calls(),
        0,
        "a frame of another size was detected"
    );
    let other_size = StageError::capture(CaptureErrorKind::FormatNotOffered);
    let status = harness.wait_status(|status| {
        status.sent == 2 && status.inference == InferenceState::Failed(other_size)
    });
    assert_eq!(status.inference, InferenceState::Failed(other_size));
}

#[test]
fn an_inference_error_sends_neutral_and_does_not_update_the_tracker() {
    // Frame 3 is stamped between frames 1 and 2. Had the tracker taken
    // frame 2's time after its detect error, it would refuse frame 3 as
    // going back in time, and frame 3 would be neutral.
    let mut harness = Setup {
        detect: script(|n| match n {
            2 => Step::Fail(DETECT_RETRY),
            _ => one(face_a()),
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(covered(&harness.send(1, 1000), 1, face_a()));
    let sent = harness.send(2, 3000);
    assert!(is_neutral(&sent));
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy));
    let sent = harness.send(3, 2000);
    assert!(covered(&sent, 3, face_a()), "{sent:?}");
}

#[test]
fn a_hung_detector_sends_neutral_within_the_limit_without_a_new_plan() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 1 {
                Step::Hold([Some(face_a()), None])
            } else {
                NOTHING
            }
        }),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    harness.skip_sent();
    for _ in 0..2 {
        let sent = harness.next();
        assert!(is_neutral(&sent));
        assert_eq!(frame_number(&sent.bytes), None);
    }
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
}

#[test]
fn a_late_pair_is_not_sent() {
    // Timed from capture: the run returns after the limit, so its pair is
    // late however fresh its hand-over is.
    let mut harness = Setup {
        detect: script(|n| {
            if n == 1 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 1000);
    harness.detector.wait_held(1);
    harness.set_clock(1000 + 61_000);
    harness.detector.release();
    assert!(is_neutral(&harness.next()));
    let sent = harness.send(2, 62_100);
    assert!(covered(&sent, 2, face_a()), "{sent:?}");
    assert_eq!(harness.wait_status(|status| status.sent == 3).late, 1);
}

#[test]
fn a_late_pair_is_counted_by_its_age_at_take() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 1 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    // Pair 1 is taken 700 ms after its capture: late against the 100 ms
    // limit, in bucket 1. The clock moves by at most the limit until the
    // detector holds pair 1, so no capture-timeout pair stamped earlier
    // turns late; one that waits through the jump to 800 is as old as
    // pair 1 give or take the limit, so every late pair lands in bucket 1.
    harness.deliver(1, 100);
    harness.detector.wait_held(1);
    harness.set_clock(800);
    harness.detector.release();
    let status = harness.wait_status(|status| status.late >= 1);
    assert_eq!(status.timing.late_ages, [0, status.late, 0]);
}

#[test]
fn a_gap_between_two_sent_pairs_is_counted_in_its_bucket() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 1 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    // Pair 1 is captured at 0 and taken at 100, the oldest it may be: the
    // gap to pair 2 is 550 from the capture (bucket 1) but 450 from the
    // take (bucket 0).
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    harness.set_clock(100);
    harness.detector.release();
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.deliver(2, 550);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    let status = harness.wait_status(|status| status.timing.gaps != [0; 3]);
    assert_eq!(status.timing.gaps, [0, 1, 0]);
}

#[test]
fn an_open_gap_is_counted_at_stop() {
    let mut harness = Setup {
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.set_clock(1500);
    let handle = harness.pipeline().status_handle();
    harness.finish();
    assert_eq!(handle.status().timing.gaps, [0, 0, 1]);
}

#[test]
fn pairs_on_time_count_no_gap() {
    let mut harness = Setup::default().start();
    harness.next();
    for n in 1..=5 {
        harness.send(n, 100 * u64::from(n));
    }
    let status = harness.wait_status(|status| status.sent == 6);
    assert_eq!(status.timing.gaps, [0; 3]);
}

#[test]
fn a_frame_taken_before_sleep_is_not_sent_after_wake() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 1000);
    harness.cover.wait_held(1);
    harness.deliver(2, 1100);
    harness.detector.wait_frame(2);
    // The machine sleeps for a minute while pair 2 waits behind the send.
    harness.set_clock(1100 + 61_000);
    harness.cover.release();
    // Frame 1 was fresh when taken and turned late while it was drawn;
    // pair 2 was late when taken.
    for _ in 0..2 {
        let sent = harness.next();
        assert!(is_neutral(&sent), "{sent:?}");
    }
    assert_eq!(harness.wait_status(|status| status.sent == 3).late, 2);
}

#[test]
fn a_frame_shown_as_is_before_sleep_is_not_sent_after_wake() {
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        cover: script(|n| {
            if n == 2 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        settings: settings(FaceLostSetting::ShowAsIs),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(is_neutral(&harness.send(1, 0)));
    harness.deliver(2, 600);
    harness.cover.wait_held(1);
    harness.set_clock(600 + 61_000);
    harness.cover.release();
    let sent = harness.next();
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(bare_pixels(&sent, 2, whole_frame()), 0);
    assert_eq!(harness.wait_status(|status| status.sent == 3).late, 1);
}

#[test]
fn a_no_person_plan_is_not_reused_after_the_inference_timeout() {
    // Frame 2 is shown as is (no face past the start-up window); then the
    // detector hangs on frame 3. Frame 2 waits in the capture mailbox while
    // frame 1 is held, so no capture timeout falls between them.
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 3 => Step::Hold([None, None]),
            _ => NOTHING,
        }),
        settings: settings(FaceLostSetting::ShowAsIs),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    harness.deliver(2, 600);
    harness.detector.release();
    let shown = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    let sent = harness.next_matching(|sent| sent.policy == shown);
    assert_eq!(
        bare_pixels(&sent, 2, whole_frame()),
        (WIDTH * HEIGHT) as usize
    );
    harness.deliver(3, 700);
    harness.detector.wait_held(2);
    harness.skip_sent();
    for _ in 0..2 {
        assert!(is_neutral(&harness.next()));
    }
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
}

#[test]
fn a_panic_in_inference_sends_neutral_and_the_detector_is_rebuilt() {
    let mut harness = Setup {
        detect: script(|n| if n == 2 { Step::Panic } else { one(face_a()) }),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.deliver(2, 100);
    harness.detector.wait_frame(2);
    harness.skip_sent();
    assert!(is_neutral(&harness.next()));
    harness.deliver(3, 200);
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(3));
    assert!(covered(&sent, 3, face_a()), "{sent:?}");
    assert_eq!(harness.detector.builds(), 2);
    assert_eq!(harness.detector.alive(), 1);
}

#[test]
fn a_panic_in_the_cover_sends_nothing_for_that_frame_then_recovers() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 2 {
                CoverStep::Panic
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(covered(&harness.send(1, 0), 1, face_a()));
    harness.deliver(2, 100);
    harness.cover.wait_frame(2);
    let sent = harness.send(3, 200);
    assert!(covered(&sent, 3, face_a()), "{sent:?}");
    assert_eq!(harness.cover.builds(), 2);
    assert_eq!(harness.wait_status(|status| status.sent == 3).sent, 3);
}

#[test]
fn panics_on_both_threads_never_exhaust_the_plans() {
    // All three plans in use: the output holds frame 1's in the cover, the
    // mailbox holds pair 2's, inference holds its own; then inference
    // panics once and the cover twice.
    let mut harness = Setup {
        detect: script(|n| if n == 3 { Step::Panic } else { one(face_a()) }),
        cover: script(|n| match n {
            1 => CoverStep::Hold,
            4 | 5 => CoverStep::Panic,
            _ => CoverStep::Draw,
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 100);
    harness.cover.wait_held(1);
    for n in 2..=4 {
        harness.deliver(n, 100 * u64::from(n));
        harness.detector.wait_frame(n);
        if n == 3 {
            // Frame 3's pool slot must be free before frame 4 arrives, or
            // the capture drops frame 4 (three slots: frames 1 to 3).
            harness.wait_status(|status| status.inference == InferenceState::Unavailable);
        }
    }
    harness.wait_status(|status| status.dropped_pairs == 1);
    harness.cover.release();
    harness.cover.wait_frame(4);
    harness.deliver(5, 500);
    harness.cover.wait_frame(5);
    harness.skip_sent();
    for n in 6..=9 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
}

#[test]
fn a_detector_that_cannot_be_built_sends_neutral_and_reports_it() {
    let mut harness = Setup {
        detector_builds: script(|_| Some(DETECT_RESTART)),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(is_neutral(&harness.send(1, 0)));
    assert!(is_neutral(&harness.send(2, 100)));
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.inference, InferenceState::Failed(DETECT_RESTART));
    assert_eq!(
        harness.detector.builds(),
        1,
        "rebuilt before a capture timeout passed"
    );
    assert!(is_neutral(&harness.send(3, 31_000)));
    assert_eq!(harness.detector.builds(), 2);
}

#[test]
fn a_cover_that_cannot_be_built_sends_neutral_and_reports_it() {
    let mut harness = Setup {
        cover_builds: script(|build| (build == 0).then_some(RENDER_RESTART)),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(is_neutral(&harness.send(1, 0)));
    let status = harness.wait_status(|status| status.sent == 2);
    assert_eq!(status.output, Some(RENDER_RESTART));
    // Built again once a capture timeout of capture time has passed.
    assert!(covered(&harness.send(2, 31_000), 2, face_a()));
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.output, None);
}

#[test]
fn a_camera_that_cannot_be_made_reports_fatal_and_stops() {
    let mut harness = Setup {
        camera_fails: Some(OUTPUT_FATAL),
        ..Setup::default()
    }
    .start();
    let status = harness.wait_status(|status| !status.running);
    assert_eq!(status.output, Some(OUTPUT_FATAL));
    // The inference thread ends by itself, at the latest with its next
    // frame; nothing is ever sent.
    harness.deliver(1, 0);
    harness.wait_status(|status| status.inference == InferenceState::Stopped);
    assert_eq!(harness.detector.alive(), 0);
    assert_eq!(harness.observer.sent(), 0);
}

#[test]
fn a_camera_that_fails_to_start_sends_nothing_until_it_starts() {
    let absent = StageError {
        stage: Stage::Output,
        recovery: Recovery::WaitForDevice,
    };
    let mut harness = Setup {
        camera: Box::new(move |camera| camera.fail_next_start(absent)),
        ..Setup::default()
    }
    .start();
    harness.wait_status(|status| status.output == Some(absent));
    // The pair of frame 1 ends the wait; the camera starts and its first
    // frame is the neutral one, not frame 1.
    harness.deliver(1, 0);
    assert!(is_neutral(&harness.next()));
    assert!(covered(&harness.send(2, 100), 2, face_a()));
}

// --- while no driver is fed (ADR-0023) -------------------------------------

/// Starts `setup` with its driver `present` or gone; the harness and the
/// driver's handle.
fn start_driven(present: bool, setup: Setup) -> (Harness, FakeDriver) {
    let (camera, slot) = driven(present);
    let harness = Setup { camera, ..setup }.start();
    let driver = slot.get().expect("the camera was scripted").clone();
    (harness, driver)
}

/// Delivers frame `n` at `100 * n` ms and waits until `composed` frames
/// were composed in all.
fn compose(harness: &mut Harness, n: u32, composed: u64) -> Status {
    harness.deliver(n, 100 * u64::from(n));
    harness.wait_status(|status| status.composed_frames == composed)
}

#[test]
fn the_loop_composes_and_previews_while_not_feeding() {
    let (mut harness, _driver) = start_driven(false, previewed());
    harness.wait_status(|status| status.composed_frames == 1);
    let status = compose(&mut harness, 1, 2);
    assert_eq!(status.composed, Some(PolicyOutput::Covered));
    let shown = preview_of(&mut harness, PolicyOutput::Covered);
    assert!(covered(&shown, 1, face_a()), "{shown:?}");
    assert_eq!(harness.observer.sent(), 0);
}

#[test]
fn nothing_is_published_while_not_feeding() {
    let (mut harness, _driver) = start_driven(false, Setup::default());
    harness.wait_status(|status| status.composed_frames == 1);
    compose(&mut harness, 1, 2);
    let status = compose(&mut harness, 2, 3);
    assert_eq!(status.composed, Some(PolicyOutput::Covered));
    assert_eq!((status.published, status.fallback), (None, None));
    assert_eq!(
        (status.sent, status.neutral_sent, status.not_sent),
        (0, 0, 3)
    );
    assert_eq!(harness.observer.sent(), 0);
}

#[test]
fn start_is_called_every_iteration_while_not_feeding() {
    let (mut harness, driver) = start_driven(false, Setup::default());
    harness.wait_status(|status| status.composed_frames == 1);
    for n in 1..=3 {
        compose(&mut harness, n, u64::from(n) + 1);
    }
    // One start before the start-up frame and one per pair; the loop then
    // waits for the next pair, which starts nothing.
    assert_eq!((driver.start_calls(), driver.start_tries()), (4, 4));
    let status = harness.status_now();
    assert_eq!(
        status.output.map(|error| error.recovery),
        Some(Recovery::WaitForDevice)
    );
}

#[test]
fn start_is_called_every_iteration_also_when_no_pair_comes() {
    let (harness, driver) = start_driven(
        false,
        Setup {
            limits: WATCHDOG,
            ..Setup::default()
        },
    );
    let before = harness
        .wait_status(|status| status.composed_frames >= 4)
        .composed_frames;
    let calls = driver.start_calls();
    let after = harness.status_now().composed_frames;
    // A start comes before each frame, so the count lies between the
    // frames composed before it was read and one more than those after.
    assert!(
        before <= calls && calls <= after + 1,
        "{before} {calls} {after}"
    );
}

#[test]
fn start_costs_nothing_when_fed() {
    let (mut harness, driver) = start_driven(true, Setup::default());
    assert!(is_neutral(&harness.next()));
    for n in 1..=3 {
        assert!(covered(&harness.send(n, 100 * u64::from(n)), n, face_a()));
    }
    harness.wait_status(|status| status.sent == 4);
    // Called on every pass, it tried once: a fed driver is not started again.
    assert_eq!((driver.start_calls(), driver.start_tries()), (4, 1));
}

/// The fake's driver goes while its queue is full, so sends answer
/// `Dropped` and never an error; the loop's start on the next pass still
/// notices. How long the real transport takes to notice (its listener or
/// the 5 s backstop) is the watch's, and not tested here.
#[test]
fn a_device_that_dies_with_a_full_queue_is_started_again() {
    let (mut harness, driver) = start_driven(true, Setup::default());
    harness.next();
    assert!(covered(&harness.send(1, 100), 1, face_a()));
    driver.set_room(false);
    harness.deliver(2, 200);
    harness.wait_status(|status| status.not_sent == 1);
    driver.set_present(false);
    harness.deliver(3, 300);
    harness.wait_status(|status| status.not_sent == 2);
    assert_eq!(
        driver.start_tries(),
        2,
        "the gone driver was not tried again"
    );
    driver.set_room(true);
    driver.set_present(true);
    harness.deliver(4, 400);
    assert!(is_neutral(&harness.next()));
    assert_eq!(driver.start_tries(), 3);
    assert!(covered(&harness.send(5, 500), 5, face_a()));
}

#[test]
fn the_first_frame_after_a_start_is_neutral() {
    let (mut harness, driver) = start_driven(false, Setup::default());
    harness.wait_status(|status| status.composed_frames == 1);
    compose(&mut harness, 1, 2);
    driver.set_present(true);
    harness.deliver(2, 200);
    let sent = harness.next();
    assert!(is_neutral(&sent));
    assert_eq!(frame_number(&sent.bytes), None);
    let status = harness.wait_status(|status| status.sent == 1);
    assert_eq!(status.output, None, "the start's error outlived the start");
    assert!(covered(&harness.send(3, 300), 3, face_a()));
}

/// A resting transport (on Linux: Garim's camera helper holds the device,
/// so a start answers `Ok` with the session `Owner` and feeds nothing) is
/// not a failure: its `Ok` clears the failed start before it, nothing is
/// sent while it rests, and the first frame sent once it is released is
/// the neutral one.
#[test]
fn a_resting_start_clears_a_failed_one_and_the_first_frame_after_rest_is_neutral() {
    let (mut harness, driver) = start_driven(false, Setup::default());
    let status = harness.wait_status(|status| status.composed_frames == 1);
    assert_eq!(status.transport_start, Some(ABSENT));
    driver.set_resting(true);
    let status = compose(&mut harness, 1, 2);
    assert_eq!(
        (status.transport_start, status.output, status.sent),
        (None, None, 0)
    );
    assert_eq!(harness.observer.sent(), 0);
    driver.set_present(true);
    driver.set_resting(false);
    harness.deliver(2, 200);
    let sent = harness.next();
    assert!(is_neutral(&sent));
    assert_eq!(frame_number(&sent.bytes), None);
    assert!(covered(&harness.send(3, 300), 3, face_a()));
}

/// A transport that rests from its first start (no start ever failed)
/// still sends the neutral frame first once it is released.
#[test]
fn the_first_frame_after_a_rest_from_the_start_is_neutral() {
    let (script, slot) = driven(true);
    let mut harness = Setup {
        camera: Box::new(move |camera| {
            script(camera);
            camera.driver().set_resting(true);
        }),
        ..Setup::default()
    }
    .start();
    let driver = slot.get().expect("the camera was scripted").clone();
    harness.wait_status(|status| status.composed_frames == 1);
    let status = compose(&mut harness, 1, 2);
    assert_eq!(
        (status.transport_start, status.output, status.sent),
        (None, None, 0)
    );
    assert_eq!(harness.observer.sent(), 0);
    driver.set_resting(false);
    harness.deliver(2, 200);
    let sent = harness.next();
    assert!(is_neutral(&sent));
    assert_eq!(frame_number(&sent.bytes), None);
    assert!(covered(&harness.send(3, 300), 3, face_a()));
}

/// A cover that failed with `Fatal` stays failed for its settings. A late
/// pair (no cover runs) while a start fails shows the start's error; the
/// start that then succeeds puts the cover's standing error back.
#[test]
fn the_covers_error_is_shown_again_after_a_start_succeeds() {
    let render_fatal = StageError {
        stage: Stage::Render,
        recovery: Recovery::Fatal,
    };
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            cover_builds: script(move |build| (build == 0).then_some(render_fatal)),
            ..Setup::default()
        },
    );
    assert!(is_neutral(&harness.next()));
    harness.deliver(1, 0);
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.sent == 2);
    assert_eq!(status.output, Some(render_fatal));
    driver.set_present(false);
    harness.set_clock(100_000);
    harness.deliver_ahead_of_clock(2, 30_000, size());
    let status = harness.wait_status(|status| status.composed_frames == 3);
    assert_eq!(
        status.output.map(|error| error.recovery),
        Some(Recovery::WaitForDevice)
    );
    driver.set_present(true);
    harness.deliver(3, 100_100);
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.output, Some(render_fatal));
}

/// `status.output` holds the last error. A cover error is replaced by a
/// failed start's error; the cover is then built again, and the start
/// that succeeds clears its own error, leaving none.
#[test]
fn a_start_after_a_cover_error_and_a_failed_start_leaves_no_output_error() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            cover_builds: script(|build| (build == 0).then_some(RENDER_RESTART)),
            ..Setup::default()
        },
    );
    assert!(is_neutral(&harness.next()));
    harness.deliver(1, 0);
    harness.next();
    let status = harness.wait_status(|status| status.sent == 2);
    assert_eq!(status.output, Some(RENDER_RESTART));
    // Past the cover's back-off, so it is built again and succeeds.
    driver.set_present(false);
    harness.deliver(2, 40_000);
    let status = harness.wait_status(|status| status.composed_frames == 3);
    assert_eq!(
        status.output.map(|error| error.recovery),
        Some(Recovery::WaitForDevice)
    );
    driver.set_present(true);
    harness.deliver(3, 40_100);
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.output, None);
    assert!(covered(&harness.send(4, 40_200), 4, face_a()));
    assert_eq!(harness.wait_status(|status| status.sent == 4).output, None);
}

#[test]
fn the_neutral_after_start_survives_a_dropped_send() {
    let slot = std::sync::Arc::new(std::sync::OnceLock::new());
    let filled = std::sync::Arc::clone(&slot);
    let mut harness = Setup {
        camera: Box::new(move |camera| {
            camera.set_room(false);
            let _ = filled.set(camera.driver());
        }),
        ..Setup::default()
    }
    .start();
    let driver: FakeDriver = slot.get().unwrap().clone();
    harness.wait_status(|status| status.not_sent == 1);
    for n in 1..=2 {
        harness.deliver(n, 100 * u64::from(n));
        harness.wait_status(|status| status.not_sent == u64::from(n) + 1);
    }
    driver.set_room(true);
    harness.deliver(3, 300);
    let sent = harness.next();
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(frame_number(&sent.bytes), None);
    assert!(covered(&harness.send(4, 400), 4, face_a()));
}

#[test]
fn a_neutral_composed_while_not_feeding_does_not_satisfy_the_neutral_after_start() {
    let (mut harness, driver) = start_driven(
        false,
        Setup {
            detect: script(|n| match n {
                2 => Step::Fail(DETECT_RETRY),
                _ => one(face_a()),
            }),
            ..Setup::default()
        },
    );
    harness.wait_status(|status| status.composed_frames == 1);
    compose(&mut harness, 1, 2);
    let status = compose(&mut harness, 2, 3);
    assert_eq!(status.composed, Some(PolicyOutput::Neutral));
    driver.set_present(true);
    harness.deliver(3, 300);
    let sent = harness.next();
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(frame_number(&sent.bytes), None);
    assert!(covered(&harness.send(4, 400), 4, face_a()));
}

// --- the transport's start in the status (ADR-0023, decision 3) ------------

const ABSENT: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

#[test]
fn the_transport_start_is_none_before_any_start_failed() {
    let (mut harness, _driver) = start_driven(true, Setup::default());
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.sent == 1);
    assert_eq!(status.transport_start, None);
}

/// The moment between the start that succeeds and its send's judgement
/// (session still `NotFeeding`, field already `None`) is not observed: the
/// status holds no session and the fake's signals belong to the pipeline's
/// camera. What is pinned: `Some` while starts fail, `None` once the pass
/// whose start succeeded has handed its neutral frame over.
#[test]
fn the_status_names_a_failed_transport_start_until_one_succeeds() {
    let (mut harness, driver) = start_driven(false, Setup::default());
    let status = harness.wait_status(|status| status.composed_frames == 1);
    assert_eq!(status.transport_start, Some(ABSENT));
    let status = compose(&mut harness, 1, 2);
    assert_eq!(
        status.transport_start,
        Some(ABSENT),
        "a later try forgot it"
    );
    driver.set_present(true);
    harness.deliver(2, 200);
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.sent == 1);
    assert_eq!(status.transport_start, None);
}

/// The state the field exists for: the session reads `NotFeeding` and no
/// start failed. The fake's sends are scripted to judge `NotFeeding`, so
/// the session still reads it after the pass whose start succeeded.
#[test]
fn a_start_in_flight_reads_not_feeding_with_no_failed_start() {
    let slot = std::sync::Arc::new(std::sync::OnceLock::new());
    let filled = std::sync::Arc::clone(&slot);
    let mut harness = Setup {
        camera: Box::new(move |camera| {
            camera.set_session(SessionState::NotFeeding);
            let driver = camera.driver();
            driver.set_present(false);
            let _ = filled.set((driver, camera.signals()));
        }),
        ..Setup::default()
    }
    .start();
    let (driver, signals) = slot.get().expect("the camera was scripted").clone();
    let status = harness.wait_status(|status| status.composed_frames == 1);
    assert_eq!(status.transport_start, Some(ABSENT));
    driver.set_present(true);
    harness.deliver(1, 100);
    let status = harness.wait_status(|status| status.composed_frames == 2);
    assert_eq!(
        (status.transport_start, signals.session()),
        (None, SessionState::NotFeeding)
    );
}

#[test]
fn a_send_or_cover_error_does_not_set_the_transport_start() {
    let harness = Setup {
        camera: Box::new(|camera| camera.fail_next_send(OUTPUT_RETRY)),
        ..Setup::default()
    }
    .start();
    let status = harness.wait_status(|status| status.output == Some(OUTPUT_RETRY));
    assert_eq!(status.transport_start, None, "a send's error");
    let mut harness = Setup {
        cover_builds: script(|build| (build == 0).then_some(RENDER_RESTART)),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 0);
    let status = harness.wait_status(|status| status.output == Some(RENDER_RESTART));
    assert_eq!(status.transport_start, None, "a cover's error");
}

/// A send error cannot follow a failed start before a start succeeds (no
/// send reaches the driver while not feeding), so the send error comes in
/// the pass whose start succeeds: the start's error goes, the send's stays.
#[test]
fn a_send_error_stays_in_output_when_the_start_succeeds() {
    let mut harness = Setup {
        camera: Box::new(|camera| {
            camera.fail_next_start(ABSENT);
            camera.fail_next_send(OUTPUT_RETRY);
        }),
        ..Setup::default()
    }
    .start();
    let status = harness.wait_status(|status| status.composed_frames == 1);
    assert_eq!(
        (status.transport_start, status.output),
        (Some(ABSENT), Some(ABSENT))
    );
    harness.deliver(1, 0);
    let status = harness.wait_status(|status| status.composed_frames == 2);
    assert_eq!(
        (status.transport_start, status.output),
        (None, Some(OUTPUT_RETRY))
    );
}

#[test]
fn not_feeding_follows_cover_policy_when_model_returns_nothing() {
    let (mut harness, _driver) = start_driven(
        false,
        Setup {
            detect: script(|_| NOTHING),
            ..previewed()
        },
    );
    harness.wait_status(|status| status.composed_frames == 1);
    harness.deliver(1, 0);
    harness.wait_status(|status| status.composed_frames == 2);
    harness.deliver(2, 600);
    let status = harness.wait_status(|status| status.composed_frames == 3);
    let blurred = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(status.composed, Some(blurred));
    let shown = preview_of(&mut harness, blurred);
    assert_eq!(bare_pixels(&shown, 2, whole_frame()), 0);
    assert_eq!((status.published, status.sent), (None, 0));
}

#[test]
fn not_feeding_sends_neutral_frame_when_model_errors_or_times_out() {
    // The error.
    let (mut harness, _driver) = start_driven(
        false,
        Setup {
            detect: script(|n| match n {
                2 => Step::Fail(DETECT_RETRY),
                _ => one(face_a()),
            }),
            ..previewed()
        },
    );
    harness.wait_status(|status| status.composed_frames == 1);
    assert_eq!(
        compose(&mut harness, 1, 2).composed,
        Some(PolicyOutput::Covered)
    );
    let status = compose(&mut harness, 2, 3);
    assert_eq!(status.composed, Some(PolicyOutput::Neutral));
    assert!(is_neutral(&preview_of(&mut harness, PolicyOutput::Neutral)));
    assert_eq!((status.published, status.sent), (None, 0));
    drop(harness);
    // The time-out: the watchdog's neutral frame, previewed, not sent.
    let (mut harness, _driver) = start_driven(
        false,
        Setup {
            detect: script(|n| match n {
                2 => Step::Hold([Some(face_a()), None]),
                _ => one(face_a()),
            }),
            limits: WATCHDOG,
            ..previewed()
        },
    );
    harness.deliver(1, 0);
    harness.wait_status(|status| status.inference == InferenceState::Running);
    harness.deliver(2, 100);
    harness.detector.wait_held(1);
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    let shown = preview_of(&mut harness, PolicyOutput::Neutral);
    assert!(is_neutral(&shown));
    assert_eq!(frame_number(&shown.bytes), None);
    let status = harness.status_now();
    assert_eq!((status.published, status.sent), (None, 0));
}

#[test]
fn wake_from_sleep_at_the_same_size_sends_the_neutral_frame() {
    let mut harness = Setup {
        detect: script(|n| if n == 3 { NOTHING } else { one(face_a()) }),
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(covered(&harness.send(1, 0), 1, face_a()));
    assert!(covered(&harness.send(2, 100), 2, face_a()));
    // The wake: a capture error, then frames of a new generation an hour on.
    harness.fail(TIMEOUT);
    assert!(is_neutral(&harness.next()));
    let sent = harness.send(3, 3_600_000);
    assert!(is_neutral(&sent), "face A held across the sleep");
    assert!(covered(&harness.send(4, 3_600_100), 4, face_a()));
}

#[test]
fn model_returns_nothing_follows_the_cover_policy() {
    use FaceLostSetting::*;
    for face_lost in [StrongBlur, WholeFrameCover(WholeFrameFill::Solid), ShowAsIs] {
        let mut harness = Setup {
            detect: script(|_| NOTHING),
            settings: settings(face_lost),
            ..Setup::default()
        }
        .start();
        harness.next();
        assert!(
            is_neutral(&harness.send(1, 0)),
            "start-up under {face_lost:?}"
        );
        let sent = harness.send(2, 600);
        assert_eq!(sent.policy, PolicyOutput::FaceNotFound(face_lost));
        let bare = bare_pixels(&sent, 2, whole_frame());
        if face_lost == ShowAsIs {
            assert_eq!(bare, (WIDTH * HEIGHT) as usize);
            let status = harness.wait_status(|status| status.sent == 3);
            assert_eq!(status.published, Some(PolicyOutput::FaceNotFound(ShowAsIs)));
        } else {
            assert_eq!(bare, 0, "{face_lost:?}");
        }
    }
}

#[test]
fn settings_changed_while_running_take_effect() {
    let mut harness = Setup::default().start();
    harness.next();
    assert!(filled(&harness.send(1, 0), face_a(), COLOUR));
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render = render(OTHER_COLOUR);
    harness.pipeline().set_settings(changed);
    assert!(filled(&harness.send(2, 100), face_a(), OTHER_COLOUR));
    assert_eq!(harness.cover.builds(), 2);
}

#[test]
fn stop_joins_and_nothing_is_sent_afterwards() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 0);
    harness.cover.wait_held(1);
    drop(harness.capture.take());
    let pipeline = harness.pipeline.take().unwrap();
    let (done, stopped) = mpsc::channel();
    let stopper = std::thread::spawn(move || {
        pipeline.stop();
        done.send(()).unwrap();
    });
    // Frame 1 is still being drawn, so `stop` cannot have returned.
    assert!(
        stopped.recv_timeout(Duration::from_millis(100)).is_err(),
        "stop returned while a frame was in flight"
    );
    harness.cover.release();
    stopped.recv_timeout(GUARD).unwrap();
    stopper.join().unwrap();
    let sent = harness.observer.sent();
    assert_eq!(harness.cover.alive(), 0, "the output thread outlived stop");
    assert_eq!(harness.observer.sent(), sent);
}

#[test]
fn a_status_handle_outlives_its_pipeline() {
    let mut harness = Setup::default().start();
    harness.next();
    harness.send(1, 0);
    let handle = harness.pipeline().status_handle();
    // A closed capture is answered with a neutral frame, as the cover
    // policy requires; it is waited for here, because stopping first would
    // race it. The loop then sends nothing more until it stops. The wait
    // counts the frame: the start-up frame was neutral too, and the status
    // may not show frame 1 yet when its send was observed.
    drop(harness.capture.take());
    harness.wait_status(|status| status.sent == 3);
    harness.finish();
    let status = handle.status();
    assert!(!status.running);
    let last = (status.sent, status.published);
    assert_eq!(last, (3, Some(PolicyOutput::Neutral)), "{status:?}");
}

#[test]
fn a_status_handle_reads_while_a_stop_hangs() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 0);
    harness.cover.wait_held(1);
    drop(harness.capture.take());
    let handle = harness.pipeline().status_handle();
    let pipeline = harness.pipeline.take().unwrap();
    let (done, stopped) = mpsc::channel();
    let stopper = std::thread::spawn(move || {
        pipeline.stop();
        done.send(()).unwrap();
    });
    // The stop is joining the output thread, held inside frame 1's cover.
    let (answer, answered) = mpsc::sync_channel(1);
    let reader = handle.clone();
    std::thread::spawn(move || answer.send(reader.status()).unwrap());
    let status = answered.recv_timeout(GUARD);
    assert!(stopped.try_recv().is_err(), "the stop did not hang");
    harness.cover.release();
    stopped.recv_timeout(GUARD).unwrap();
    stopper.join().unwrap();
    let status = status.expect("the handle waited behind the stop");
    assert_eq!(status.published, Some(PolicyOutput::Neutral));
    assert!(!handle.status().running);
}

#[test]
fn stop_returns_while_the_detector_is_hung() {
    let mut harness = Setup {
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    let pipeline = harness.pipeline.take().unwrap();
    let (done, stopped) = mpsc::channel();
    std::thread::spawn(move || {
        pipeline.stop();
        let _ = done.send(());
    });
    let returned = stopped.recv_timeout(Duration::from_secs(2));
    harness.detector.release();
    assert!(returned.is_ok(), "stop waited for the hung detector");
}

#[test]
fn the_status_follows_what_was_sent() {
    let mut harness = Setup::default().start();
    harness.next();
    harness.send(1, 0);
    let status = harness
        .wait_status(|status| status.sent == 2 && status.inference == InferenceState::Running);
    assert_eq!(status.published, Some(PolicyOutput::Covered));
    assert_eq!(status.fallback, None);
    assert_eq!((status.neutral_sent, status.capture), (1, None));
    assert_eq!(status.inference, InferenceState::Running);
    harness.fail(TIMEOUT);
    harness.next();
    let status = harness.wait_status(|status| status.sent == 3 && status.capture == Some(TIMEOUT));
    assert_eq!(status.published, Some(PolicyOutput::Neutral));
    assert_eq!((status.neutral_sent, status.capture), (2, Some(TIMEOUT)));
    harness.send(2, 100);
    let status = harness.wait_status(|status| status.sent == 4 && status.capture.is_none());
    assert_eq!(status.capture, None);
}

#[test]
fn a_dropped_frame_does_not_change_what_was_published() {
    let mut harness = Setup {
        camera: Box::new(|camera| camera.set_room(false)),
        ..Setup::default()
    }
    .start();
    harness.wait_status(|status| status.not_sent == 1);
    harness.deliver(1, 0);
    let status = harness.wait_status(|status| status.not_sent == 2);
    assert_eq!(
        (status.published, status.fallback, status.sent),
        (None, None, 0)
    );
}

#[test]
fn after_a_send_error_the_next_frame_is_neutral() {
    // The start-up frame's send fails; frame 1, which has a face, must
    // still go out neutral.
    let mut harness = Setup {
        camera: Box::new(|camera| camera.fail_next_send(OUTPUT_RETRY)),
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    let sent = harness.next();
    assert!(is_neutral(&sent));
    assert_eq!(frame_number(&sent.bytes), None);
    assert!(covered(&harness.send(2, 100), 2, face_a()));
}

#[test]
fn start_refuses_a_capture_timeout_not_below_the_output_limit() {
    let capture = FakeCapture::new();
    let (_camera, mut receivers) = open_fake(&capture, size(), std::num::NonZeroU8::MIN).unwrap();
    let limits = Limits {
        capture_timeout: Duration::from_millis(100),
        output_limit: Duration::from_millis(100),
    };
    let started = Pipeline::start(
        receivers.remove(0),
        size(),
        || garim_vcam::fake::FakeCamera::new(size()).map_err(|_| OUTPUT_FATAL),
        || -> Result<ScriptedDetector, StageError> { Err(DETECT_RESTART) },
        |_| -> Result<ScriptedCover, StageError> { Err(RENDER_RESTART) },
        settings(FaceLostSetting::StrongBlur),
        limits,
        PolicyConfig::default(),
        std::sync::Arc::new(|| at(0)),
        Preview::Off,
    );
    assert_eq!(started.err(), Some(OUTPUT_FATAL));
}

/// One scripted scene: each frame's time and the faces A and B detected in
/// it.
fn sequence() -> Vec<(u64, [Option<garim_core::PixelRect>; 2])> {
    let (a, b) = (Some(face_a()), Some(face_b()));
    let mut frames = Vec::new();
    let mut add = |count: u64, faces| {
        for _ in 0..count {
            frames.push((100 * frames.len() as u64, faces));
        }
    };
    add(4, [a, None]); // sitting still
    add(2, [None, None]); // turning away within the grace period
    add(1, [a, None]);
    add(7, [None, None]); // turning away past it
    add(1, [a, None]);
    add(3, [a, b]); // two people
    add(1, [None, b]); // a hand over face A
    add(1, [a, b]);
    add(8, [None, None]); // both leave
    frames
}

#[test]
fn scripted_sequences_keep_every_required_face_covered_under_each_face_lost_setting() {
    use FaceLostSetting::*;
    let grace = PolicyConfig::default().grace_period().as_millis() as u64;
    for face_lost in [StrongBlur, WholeFrameCover(WholeFrameFill::Solid), ShowAsIs] {
        let frames = sequence();
        let script_frames = frames.clone();
        let mut harness = Setup {
            detect: script(move |n| Step::Faces(script_frames[n as usize - 1].1)),
            settings: settings(face_lost),
            ..Setup::default()
        }
        .start();
        harness.next();
        let mut last_seen = [None::<u64>; 2];
        for (index, (time, faces)) in frames.iter().enumerate() {
            let n = index as u32 + 1;
            let sent = harness.send(n, *time);
            for (seen, face) in last_seen.iter_mut().zip(faces) {
                if face.is_some() {
                    *seen = Some(*time);
                }
            }
            // A face lost within the grace period makes the frame Holding,
            // even while another is detected.
            let held = last_seen.iter().zip(faces).any(|(seen, face)| {
                face.is_none() && seen.is_some_and(|seen| time - seen <= grace)
            });
            let expected = if held {
                PolicyOutput::Holding
            } else if faces.iter().any(Option::is_some) {
                PolicyOutput::Covered
            } else {
                PolicyOutput::FaceNotFound(face_lost)
            };
            assert_eq!(sent.policy, expected, "{face_lost:?}, frame {n}");
            for (seen, face) in last_seen.iter().zip([face_a(), face_b()]) {
                let Some(seen) = seen else { continue };
                let bare = bare_pixels(&sent, n, face);
                let held = time - seen <= grace;
                if held || face_lost != ShowAsIs {
                    assert_eq!(bare, 0, "{face_lost:?}, frame {n}: {sent:?}");
                } else if bare > 0 {
                    assert_eq!(sent.policy, PolicyOutput::FaceNotFound(ShowAsIs));
                }
            }
        }
    }
}

#[test]
fn a_detector_that_restarts_on_every_frame_is_rebuilt_at_most_once_per_capture_timeout() {
    let mut harness = Setup {
        detect: script(|_| Step::Fail(DETECT_RESTART)),
        ..Setup::default()
    }
    .start();
    harness.next();
    for (n, time) in [(1, 0), (2, 100), (3, 200)] {
        assert!(is_neutral(&harness.send(n, time)));
    }
    assert_eq!(harness.detector.builds(), 1);
    assert!(is_neutral(&harness.send(4, 31_000)));
    assert_eq!(harness.detector.builds(), 2);
}

#[test]
fn a_cover_that_fails_to_build_is_rebuilt_at_most_once_per_capture_timeout() {
    let mut harness = Setup {
        cover_builds: script(|_| Some(RENDER_RESTART)),
        ..Setup::default()
    }
    .start();
    harness.next();
    for (n, time) in [(1, 0), (2, 100), (3, 200)] {
        assert!(is_neutral(&harness.send(n, time)));
    }
    assert_eq!(harness.cover.builds(), 1);
    assert!(is_neutral(&harness.send(4, 31_000)));
    assert_eq!(harness.cover.builds(), 2);
}

#[test]
fn a_panic_on_the_output_thread_outside_the_frame_stops_the_loop() {
    // The clock panics when the output thread reads it for frame 1's age,
    // outside the frame's panic boundary.
    let mut harness = Setup {
        clock_panics_at: Some(1000),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 1000);
    harness.wait_status(|status| !status.running);
    harness.deliver(2, 1100);
    harness.wait_status(|status| status.inference == InferenceState::Stopped);
    assert_eq!(harness.observer.sent(), 1);
}

/// The class and the answer of a fresh thread raised for `role`, or of a
/// plain one for `None`.
fn reference_thread(role: Option<LoopThread>) -> (Option<Raised>, ThreadClass) {
    std::thread::spawn(move || {
        let raised = role.map(platform::raise_loop_thread);
        (raised, platform::current_thread_class())
    })
    .join()
    .unwrap()
}

/// Takes the report from `thread` ("output" or "inference").
fn report_from(reports: &mpsc::Receiver<(&'static str, ThreadClass)>, thread: &str) -> ThreadClass {
    let (from, class) = reports
        .recv_timeout(GUARD)
        .unwrap_or_else(|error| panic!("no report from the {thread} thread: {error}"));
    assert_eq!(from, thread, "the reports came in another order");
    class
}

#[test]
fn each_loop_thread_raises_itself_and_the_starter_does_not() {
    let (output_raised, output_reference) = reference_thread(Some(LoopThread::Output));
    let (inference_raised, inference_reference) = reference_thread(Some(LoopThread::Inference));
    let (_, plain) = reference_thread(None);
    let (sender, reports) = mpsc::channel();
    let starter_before = platform::current_thread_class();
    let mut harness = Setup {
        thread_report: Some(sender),
        ..Setup::default()
    }
    .start();
    let starter_after = platform::current_thread_class();
    let output = report_from(&reports, "output");
    harness.deliver(1, 0);
    let inference = report_from(&reports, "inference");
    assert_eq!(output, output_reference, "the output thread");
    assert_eq!(inference, inference_reference, "the inference thread");
    assert_eq!(starter_before, starter_after, "the starting thread");
    for (raised, reference) in [
        (output_raised, output_reference),
        (inference_raised, inference_reference),
    ] {
        if raised.map(|raised| raised.speed) == Some(RaiseStep::Done) {
            assert_ne!(reference, plain, "{raised:?} left the default class");
        }
    }
}

#[test]
fn a_face_lost_setting_changed_while_running_takes_effect_on_the_next_frame() {
    use FaceLostSetting::*;
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    assert_eq!(
        harness.send(2, 600).policy,
        PolicyOutput::FaceNotFound(StrongBlur)
    );
    harness.pipeline().set_settings(settings(ShowAsIs));
    assert_eq!(
        harness.send(3, 700).policy,
        PolicyOutput::FaceNotFound(ShowAsIs)
    );
}

#[test]
fn a_margin_changed_while_running_takes_effect_on_the_next_frame() {
    // Face A spans columns 56 to 67; column 52 is outside its snug region
    // (one pixel each side) and inside its very generous one (six).
    let beside = rect(52, 36, 1);
    let mut snug = settings(FaceLostSetting::StrongBlur);
    snug.margin = garim_core::CoverMargin::Snug;
    let mut harness = Setup {
        settings: snug,
        ..Setup::default()
    }
    .start();
    harness.next();
    assert_eq!(bare_pixels(&harness.send(1, 0), 1, beside), 1);
    let mut generous = snug;
    generous.margin = garim_core::CoverMargin::VeryGenerous;
    harness.pipeline().set_settings(generous);
    assert!(filled(&harness.send(2, 100), beside, COLOUR));
}

#[test]
fn every_plan_comes_back_through_displaced_pairs() {
    let mut harness = Setup {
        detect: script(|n| one(moving(n))),
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 100);
    harness.cover.wait_held(1);
    for n in 2..=6 {
        harness.deliver(n, 100 * u64::from(n));
        harness.detector.wait_frame(n);
        if n >= 3 {
            let displaced = u64::from(n) - 2;
            harness.wait_status(|status| status.dropped_pairs == displaced);
        }
    }
    harness.cover.release();
    harness.next();
    harness.next();
    for n in 7..=11 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(covered(&sent, n, moving(n)), "frame {n}: {sent:?}");
    }
    assert_eq!(harness.status_now().dropped_pairs, 4);
}

#[test]
fn a_pair_exactly_at_the_limit_is_sent_and_one_millisecond_older_is_not() {
    let mut harness = Setup {
        detect: script(|_| Step::Hold([Some(face_a()), None])),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.deliver(1, 1000);
    harness.detector.wait_held(1);
    harness.set_clock(1000 + 60_000);
    harness.detector.release();
    assert!(covered(&harness.next(), 1, face_a()));
    harness.deliver(2, 70_000);
    harness.detector.wait_held(2);
    harness.set_clock(70_000 + 60_001);
    harness.detector.release();
    assert!(is_neutral(&harness.next()));
}

#[test]
fn a_pair_whose_age_cannot_be_computed_is_not_sent() {
    let mut harness = Setup::default().start();
    harness.next();
    // The clock still reads 0 while the frame says it was captured at 5 s.
    harness.deliver_ahead_of_clock(1, 5000, size());
    assert!(is_neutral(&harness.next()));
}

#[test]
fn wait_for_status_gives_up_on_a_predicate_that_never_holds() {
    // Capture timeouts keep frames flowing, and so the status changing.
    let harness = Setup {
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    let gave_up = harness.pipeline().wait_for_status(|_| false, GUARD, 10);
    assert_eq!(gave_up, None);
    assert!(harness.observer.sent() >= 2, "frames were not flowing");
}

fn previewed() -> Setup {
    Setup {
        preview: Preview::On,
        ..Setup::default()
    }
}

/// The preview picture `take` returns now, as a record under `policy`.
fn preview_of(harness: &mut Harness, policy: PolicyOutput) -> Sent {
    let image = harness.take_preview().expect("no preview picture");
    as_sent(image, policy)
}

#[test]
fn the_preview_shows_the_covered_frame() {
    let mut harness = previewed().start();
    harness.next();
    let sent = harness.send(1, 0);
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    let shown = preview_of(&mut harness, PolicyOutput::Covered);
    assert_eq!(shown.bytes, sent.bytes);
    assert!(covered(&shown, 1, face_a()));
}

#[test]
fn the_preview_of_an_error_is_the_neutral_frame() {
    let mut harness = Setup {
        detect: script(|n| match n {
            2 => Step::Fail(DETECT_RETRY),
            _ => one(face_a()),
        }),
        ..previewed()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    assert!(harness.take_preview().is_some());
    let sent = harness.send(2, 100);
    assert!(is_neutral(&sent));
    let shown = preview_of(&mut harness, PolicyOutput::Neutral);
    assert!(is_neutral(&shown));
    assert_eq!(shown.bytes, sent.bytes);
}

#[test]
fn the_preview_of_a_timeout_is_the_neutral_frame() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 2 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        limits: WATCHDOG,
        ..previewed()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.wait_status(|status| status.inference == InferenceState::Running);
    harness.deliver(2, 100);
    harness.detector.wait_held(1);
    // Set only by the output thread's watchdog, after its neutral frame.
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    let shown = preview_of(&mut harness, PolicyOutput::Neutral);
    assert!(is_neutral(&shown));
    assert_eq!(frame_number(&shown.bytes), None);
}

#[test]
fn the_preview_of_nothing_detected_follows_the_cover_policy() {
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        ..previewed()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    let sent = harness.send(2, 600);
    let blurred = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    assert_eq!(sent.policy, blurred);
    let shown = preview_of(&mut harness, blurred);
    assert_eq!(shown.bytes, sent.bytes);
    assert_eq!(bare_pixels(&shown, 2, whole_frame()), 0);
}

#[test]
fn a_loop_without_a_preview_sends_the_same_frames() {
    let run = |preview| {
        let mut harness = Setup {
            detect: script(|n| match n {
                3 => Step::Fail(DETECT_RETRY),
                4 => NOTHING,
                _ => one(moving(n)),
            }),
            preview,
            ..Setup::default()
        }
        .start();
        assert_eq!(harness.preview.is_some(), preview == Preview::On);
        harness.next();
        (1..=6)
            .map(|n| {
                let sent = harness.send(n, 100 * u64::from(n));
                (sent.policy, sent.bytes)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(run(Preview::On), run(Preview::Off));
}

#[test]
fn composed_follows_a_frame_the_driver_did_not_take() {
    // The driver takes the start-up frame, the neutral one owed after a
    // start, and then has no room.
    let (mut harness, driver) = start_driven(true, Setup::default());
    assert!(is_neutral(&harness.next()));
    driver.set_room(false);
    harness.deliver(1, 0);
    let status = harness.wait_status(|status| status.not_sent == 1);
    assert_eq!(status.composed, Some(PolicyOutput::Covered));
    assert_eq!(status.published, Some(PolicyOutput::Neutral));
    assert_eq!(status.composed_frames, 2);
}

#[test]
fn composed_is_neutral_for_a_fallback() {
    let mut harness = Setup {
        detect: script(|n| match n {
            2 => Step::Fail(DETECT_RETRY),
            _ => one(face_a()),
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    let status = harness.wait_status(|status| status.composed_frames == 2);
    assert_eq!(status.composed, Some(PolicyOutput::Covered));
    harness.send(2, 100);
    let status = harness.wait_status(|status| status.composed_frames == 3);
    assert_eq!(status.composed, Some(PolicyOutput::Neutral));
    assert_eq!(status.fallback, Some(Fallback::NeutralPolicy));
}

/// Liveness after `composed_frames` stood still from one poll to another a
/// little more than `STALE_AFTER` later.
fn liveness_after_standing_still(status: &garim_app::pipeline::Status) -> Liveness {
    let start = Instant::now();
    let mut clock = StatusClock::default();
    clock.seen(status.composed_frames, start);
    let still_for = clock.seen(status.composed_frames, start + STALE_AFTER * 2);
    liveness(Some(status), still_for)
}

#[test]
fn a_stuck_output_with_inference_running_is_stopped() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 2 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    let before = harness.wait_status(|status| status.composed_frames == 2);
    harness.deliver(2, 100);
    harness.cover.wait_held(1);
    // Inference keeps writing the status while the output thread is stuck.
    for n in 3..=6 {
        harness.deliver(n, 100 * u64::from(n));
        harness.detector.wait_frame(n);
        if n >= 4 {
            let displaced = u64::from(n) - 3;
            harness.wait_status(|status| status.dropped_pairs == displaced);
        }
    }
    let stuck = harness.status_now();
    assert_ne!(stuck, before, "the status did not move");
    assert_eq!(stuck.composed_frames, 2);
    assert_eq!(stuck.composed, Some(PolicyOutput::Covered));
    assert_eq!(liveness_after_standing_still(&stuck), Liveness::Stopped);
}

#[test]
fn a_cover_that_panics_on_every_frame_is_stopped() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 1 {
                CoverStep::Draw
            } else {
                CoverStep::Panic
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    harness.wait_status(|status| status.composed_frames == 2);
    for n in 2..=4 {
        harness.deliver(n, 100 * u64::from(n));
        harness.cover.wait_frame(n);
    }
    // Frame 4's cover was entered, so frames 2 and 3 are wholly handled.
    let status = harness.status_now();
    assert_eq!(status.composed_frames, 2);
    assert_eq!(status.composed, Some(PolicyOutput::Covered));
    assert!(status.running);
    assert_eq!(liveness_after_standing_still(&status), Liveness::Stopped);
}

const NOT_FOUND: StageError = StageError::capture(CaptureErrorKind::NotFound);

/// Capture timeouts every 50 ms; no watchdog frame within the guard.
const TIMING_OUT: Limits = Limits {
    capture_timeout: Duration::from_millis(50),
    output_limit: Duration::from_secs(60),
};

/// A harness on `TIMING_OUT` whose camera reported `NotFound`, once the
/// status shows it. The short timeout is what the error's pause lasts, so
/// the loop takes frames again soon after.
fn standing_not_found(setup: Setup) -> Harness {
    let mut harness = Setup {
        limits: TIMING_OUT,
        ..setup
    }
    .start();
    harness.next();
    harness.fail(NOT_FOUND);
    harness.wait_status(|status| status.capture_standing == Some(CaptureErrorKind::NotFound));
    harness
}

#[test]
fn a_capture_error_stands_across_the_timeouts_that_follow() {
    let harness = standing_not_found(Setup::default());
    // The hand-off reports the error once; the calls after it time out.
    let status = harness.wait_status(|status| status.capture == Some(TIMEOUT));
    assert_eq!(status.capture_standing, Some(CaptureErrorKind::NotFound));
}

#[test]
fn a_camera_frame_clears_the_standing_capture_error() {
    let mut harness = standing_not_found(Setup::default());
    harness.deliver(1, 0);
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(covered(&sent, 1, face_a()));
    // Timeouts follow the frame and must not bring the error back.
    harness.wait_status(|status| status.capture_standing.is_none());
    let status = harness.wait_status(|status| status.capture == Some(TIMEOUT));
    assert_eq!(status.capture_standing, None);
}

#[test]
fn a_timeout_alone_sets_no_standing_error() {
    let mut harness = Setup {
        limits: TIMING_OUT,
        ..Setup::default()
    }
    .start();
    harness.next();
    let status = harness.wait_status(|status| status.capture == Some(TIMEOUT));
    assert_eq!(status.capture_standing, None);
    // A timeout is a timeout whatever recovery it carries.
    let escalated = StageError {
        stage: Stage::Capture(CaptureErrorKind::Timeout),
        recovery: Recovery::Restart,
    };
    harness.fail(escalated);
    let status = harness.wait_status(|status| status.capture == Some(escalated));
    assert_eq!(status.capture_standing, None);
}

#[test]
fn a_frame_of_another_size_keeps_the_capture_error_standing() {
    let small = FrameSize::new(64, 36).unwrap();
    let mut harness = standing_not_found(Setup {
        capture_size: small,
        ..Setup::default()
    });
    harness.deliver_from(1, 0, small);
    let other_size = StageError::capture(CaptureErrorKind::FormatNotOffered);
    let status =
        harness.wait_status(|status| status.inference == InferenceState::Failed(other_size));
    assert_eq!(status.capture_standing, Some(CaptureErrorKind::NotFound));
}

#[test]
fn a_frame_with_a_failed_detector_clears_the_capture_error() {
    let fatal = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Fatal,
    };
    let mut harness = standing_not_found(Setup {
        detect: script(move |_| Step::Fail(fatal)),
        ..Setup::default()
    });
    harness.deliver(1, 0);
    let status = harness.wait_status(|status| status.inference == InferenceState::Failed(fatal));
    assert_eq!(status.capture_standing, None);
}

#[test]
fn a_closed_camera_keeps_the_capture_error_standing() {
    let mut harness = Setup {
        limits: TIMING_OUT,
        ..Setup::default()
    }
    .start();
    harness.next();
    // A closed camera answers `Other` on every call, never a timeout.
    drop(harness.capture.take());
    let status = harness.wait_status(|status| {
        status.capture_standing == Some(CaptureErrorKind::Other) && status.sent >= 3
    });
    assert_eq!(
        status.capture,
        Some(StageError::capture(CaptureErrorKind::Other))
    );
}

#[test]
fn a_panic_in_planning_leaves_the_standing_capture_error() {
    let mut harness = Setup {
        detect: script(|n| if n == 1 { one(face_a()) } else { Step::Panic }),
        limits: TIMING_OUT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    harness.wait_status(|status| status.inference == InferenceState::Running);
    harness.fail(NOT_FOUND);
    harness.wait_status(|status| status.capture_standing == Some(CaptureErrorKind::NotFound));
    harness.deliver(2, 100);
    let status = harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    // Nothing is handed over for that frame, so the error still stands.
    assert_eq!(status.capture_standing, Some(CaptureErrorKind::NotFound));
}

#[test]
fn an_error_of_another_stage_leaves_the_standing_capture_error() {
    let mut harness = standing_not_found(Setup::default());
    let detect = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    harness.fail(detect);
    let status = harness.wait_status(|status| status.capture == Some(detect));
    assert_eq!(status.capture_standing, Some(CaptureErrorKind::NotFound));
}

#[test]
fn a_new_loop_starts_with_no_standing_capture_error() {
    let mut first = standing_not_found(Setup::default());
    first.finish();
    let second = Setup::default().start();
    assert_eq!(second.status_now().capture_standing, None);
}
