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

use garim_app::pipeline::BackgroundState;
use garim_core::PolicyOutput;
use garim_render::{BackgroundEffect, Bgr};
use garim_vcam::fake::Sent;
use support::*;

/// The picture background's one colour, told apart from the cover's.
const PICTURE: Bgr = Bgr {
    blue: 0x30,
    green: 0x90,
    red: 0x50,
};
const PICTURE_PIXEL: [u8; 4] = [0x30, 0x90, 0x50, 0xFF];

fn setup(background: BackgroundEffect) -> Setup {
    let mut setup = Setup {
        whole_frame: Some(PICTURE_PIXEL),
        ..Setup::default()
    };
    setup.settings.render.background = background;
    setup
}

/// Delivers frame `n`, captured at `n` × 100 ms, and returns the frame
/// composed for it.
fn step(harness: &mut Harness, n: u32) -> Sent {
    harness.deliver(n, u64::from(n) * 100);
    harness.next_composed()
}

/// The frame drawn as having no matte: under the picture the picture
/// alone; under the blur the whole frame blurred with face A covered.
fn no_matte_output(sent: &Sent, n: u32, background: BackgroundEffect) -> bool {
    match background {
        BackgroundEffect::Picture => picture_alone(sent, PICTURE_PIXEL),
        _ => whole_blur(sent, n) && filled(sent, face_a(), COLOUR),
    }
}

/// Steps frames from `first` on, each drawn as having no matte, until the
/// status reads `state` (at most 40 frames); returns the next frame number.
fn no_matte_until(
    harness: &mut Harness,
    first: u32,
    background: BackgroundEffect,
    state: BackgroundState,
) -> u32 {
    for n in first..first + 40 {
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
            assert!(filled(&sent, face_a(), COLOUR), "{n}");
            assert!(filled(&sent, rect(0, 0, 24), PICTURE), "{n}");
            let status = harness.wait_status(|status| status.sent == u64::from(n) + 1);
            assert!(status.matte_available, "{n}");
        }
    }
    assert_eq!(harness.segmenter.builds(), 1);
}

/// A segmenter that errors (`Retry`, each counted) and one that does not
/// answer: every frame after start-up is drawn as having no matte, under
/// both effects; never neutral. Three errors close the stage; a held run
/// reads not answering once the bound has passed.
#[test]
fn background_draws_no_matte_output_when_model_errors_or_times_out() {
    for background in [BackgroundEffect::Blur, BackgroundEffect::Picture] {
        let mut harness = Setup {
            segment: script(|n| {
                if n >= 2 {
                    SegmentStep::Fail(SEGMENT_RETRY)
                } else {
                    SegmentStep::Probabilities(1.0)
                }
            }),
            ..setup(background)
        }
        .start();
        assert!(is_neutral(&harness.next()));
        let next = no_matte_until(&mut harness, 1, background, BackgroundState::CannotRun);
        let sent = step(&mut harness, next);
        assert!(no_matte_output(&sent, next, background));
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
