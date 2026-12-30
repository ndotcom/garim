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

use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use garim_app::pipeline::{Detect, InferenceState, Limits, MaskHint, Pipeline, Preview, Settings};
use garim_app::pipeline::{NeutralCause, Status};
use garim_app::platform::{self, LoopThread, RaiseStep, Raised, ThreadClass};
use garim_app::view_model::{Liveness, STALE_AFTER, StatusClock, liveness};
use garim_capture::fake::{FakeCapture, open_fake};
use garim_core::{
    CaptureErrorKind, Cover, CoverInput, Covering, FaceLostSetting, Fallback, Frame, FrameMut,
    FrameSize, PolicyConfig, PolicyOutput, Recovery, RegionDraw, Slot, Stage, StageError,
};
use garim_render::{FrameCover, MaskKind, MosaicSize, RenderSettings};
use garim_vcam::fake::{FakeDriver, Sent};
use garim_vcam::{SessionState, VirtualCamera as _};
use garim_vision::Detection;
use support::*;

fn covered(sent: &Sent, n: u32, face: garim_core::PixelRect) -> bool {
    sent.policy == PolicyOutput::Covered
        && sent.fallback.is_none()
        && frame_number(&sent.bytes) == Some(n)
        && bare_pixels(sent, n, face) == 0
}

/// Frame `n` sent live under `Covered` with every pixel of `face` the
/// camera's: a face left without its mask after the hold's first mask
/// (ADR-0004's amendment of 2026-12-21).
fn left_as_the_frame(sent: &Sent, n: u32, face: garim_core::PixelRect) -> bool {
    let whole = (face.width * face.height) as usize;
    sent.policy == PolicyOutput::Covered
        && sent.fallback.is_none()
        && frame_number(&sent.bytes) == Some(n)
        && bare_pixels(sent, n, face) == whole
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

/// The whole-frame solid cover and the freeze's fall-back: pure black,
/// whatever the mask colour (ADR-0004, amendment of 2026-12-14). Written
/// out here, not taken from the renderer.
const WHOLE_FRAME_BLACK: garim_render::Bgr = garim_render::Bgr {
    blue: 0,
    green: 0,
    red: 0,
};

#[test]
fn start_up_sends_one_neutral_frame_first() {
    let mut harness = Setup::default().start();
    assert!(is_neutral(&harness.next()));
    let sent = harness.send(1, 0);
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    let status = harness.wait_status(|status| status.sent == 2);
    assert_eq!(status.neutral_sent, 1);
}

/// The loop's first frame is named for the start-up, although the start
/// before it opened a new feed, which owes a neutral frame of its own.
/// `PACED`'s output limit of a minute keeps a second frame from coming.
#[test]
fn the_first_frame_is_named_start_up() {
    let mut harness = Setup::default().start();
    assert!(is_neutral(&harness.next()));
    let status = harness.wait_status(|status| status.sent >= 1);
    assert_eq!(status.sent, 1);
    assert_eq!(
        (status.neutral_cause, status.neutral_at),
        (Some(NeutralCause::StartUp), 0)
    );
    assert_eq!(status.neutral_causes.of(NeutralCause::StartUp), 1);
    assert_eq!(status.neutral_causes.total(), 1);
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

/// What a `FrameCover` built as the product's factory builds it for the
/// harness's render settings draws for frame `n` of the harness's camera
/// under a `Covered` plan with the one region `rect`, as BGRA rows.
fn drawn_as_the_harness(n: u32, rect: garim_core::PixelRect) -> Vec<[u8; 4]> {
    use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
    use garim_core::{CoverRegion, FrameBuffer, PixelFormat};
    let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let mut view = camera.frame_mut();
    let (bytes, stride) = view.plane_mut();
    for (x, y) in (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y))) {
        let at = y as usize * stride + 4 * x as usize;
        bytes[at..at + 4].copy_from_slice(&camera_pixel(n, x, y));
    }
    let frame = camera.frame(fixed_generation(1), 0, at(0));
    let region = CoverRegion::new(rect, None, None).unwrap();
    let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
    let mut cover = real_cover_of(size(), render(COLOUR)).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    run_cover(&mut cover, frame, &plan, out.frame_mut()).unwrap();
    let mut view = out.frame_mut();
    let (bytes, stride) = view.plane_mut();
    let row = |y: usize| &bytes[y * stride..y * stride + 4 * WIDTH as usize];
    (0..HEIGHT as usize)
        .flat_map(|y| row(y).as_chunks::<4>().0.to_vec())
        .collect()
}

/// The two block colours of 보통's mosaic inside face A's box: every pixel
/// of the box lies in a 3x3 block (side 3 for the 20-pixel region), which
/// holds five pixels of one checkerboard colour and four of the other, so
/// its rounded mean is one of these two.
const MEDIUM_BLOCKS: [[u8; 4]; 2] = [[55, 49, 43, 0xFF], [64, 53, 42, 0xFF]];

/// `covered` asserts the policy, the frame and no bare pixel in the face.
/// Face A's region is then, pixel for pixel, what a cover built as the
/// harness builds it draws over that region of the same camera frame
/// (which rules out a cover of another place or size, a whole-frame blur
/// or a grey); and, independent of the renderer, every pixel of the box is
/// one of 보통's two block colours and both occur (which rules out a
/// region blur, near one colour, drawn in the mosaic's place).
#[test]
fn a_detected_face_is_covered_in_the_frame_it_was_detected_in() {
    let mut harness = Setup::default().start();
    harness.next();
    let sent = harness.send(1, 0);
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    let expected = drawn_as_the_harness(1, FACE_A_REGION);
    let region = FACE_A_REGION;
    for y in region.y..region.y + region.height as i32 {
        for x in region.x..region.x + region.width as i32 {
            let point = garim_core::LandmarkPoint { x, y };
            let want = expected[(y * WIDTH as i32 + x) as usize];
            assert_eq!(pixel_at(&sent, point), want, "({x}, {y})");
        }
    }
    let face = face_a();
    let box_pixels: Vec<[u8; 4]> = (face.y..face.y + face.height as i32)
        .flat_map(|y| (face.x..face.x + face.width as i32).map(move |x| (x, y)))
        .map(|(x, y)| pixel_at(&sent, garim_core::LandmarkPoint { x, y }))
        .collect();
    assert!(box_pixels.iter().all(|p| MEDIUM_BLOCKS.contains(p)));
    assert!(MEDIUM_BLOCKS.iter().all(|b| box_pixels.contains(b)));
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

/// `covered` carries the subject: on the checkerboard no mosaic block
/// equals a camera pixel, and the two frames' regions do not overlap, so a
/// cover drawn at the other frame's place leaves this frame's face bare.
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
    // The capture timeout must expire for real here. Frame 2 waits in the
    // detector while pair 1 is sent, so no timeout's pair can replace it.
    let mut harness = Setup {
        detect: script(held_frames),
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }
    .start();
    hold_frame_one(&mut harness);
    harness.detector.release();
    // Nothing more is delivered: after frame 2 (which a timeout's pair may
    // replace) the camera's silence times out. Only frame 2 sent covered is
    // skipped, so a frame 2 sent bare still fails the test.
    let sent = harness.next_matching(|sent| {
        !(frame_number(&sent.bytes) == Some(2) && covered(sent, 2, face_a()))
    });
    assert!(is_neutral(&sent), "{sent:?}");
    let status = harness.wait_status(|status| status.capture == Some(TIMEOUT));
    assert_ne!(status.inference, InferenceState::Unavailable);
}

/// The status counts the capture timeouts the inference thread handed
/// over, and the handle still reads the count after the stop. The silent
/// camera keeps timing out until the loop stops, so the count after the
/// stop is compared by size, not for equality.
#[test]
fn the_status_counts_the_capture_timeouts_handed_over() {
    let mut harness = Setup {
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }
    .start();
    let seen = harness
        .wait_status(|status| status.capture_timeouts >= 1)
        .capture_timeouts;
    let pipeline = harness.pipeline.take().unwrap();
    let handle = pipeline.status_handle();
    pipeline.stop();
    assert!(handle.status().capture_timeouts >= seen);
}

/// A loop started through `Pipeline::start` with the product's limits
/// (`source.rs`'s `LIMITS`, copied: 167 ms and 333 ms) waits for its frames
/// no longer than its capture timeout, so a camera that goes silent becomes
/// a capture timeout. Only the harness's guard bounds the wait: this shows
/// the timeout comes, not that it comes at 167 ms.
#[test]
fn the_products_loop_times_out_a_silent_camera() {
    let mut harness = Setup {
        limits: Limits {
            capture_timeout: Duration::from_millis(167),
            output_limit: Duration::from_millis(333),
        },
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.wait_status(|status| status.capture_timeouts >= 1);
}

/// Under `WATCHDOG` with `FrameWait::Quiet`, no capture timeout comes by
/// itself. Real time is shown to have passed by the output thread's own
/// frames: its refresh is 45 ms, and a resend and then the hold's end (at
/// least one more refresh) come after the inference thread began to wait,
/// more than the 50 ms capture timeout in all.
#[test]
fn a_quiet_loop_makes_no_capture_timeout() {
    let mut harness = Setup {
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    let (sent, resent) = harness.next_resent();
    assert!(resent, "{sent:?}");
    harness.set_clock(1001);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
    let status = harness.status_now();
    assert_eq!(status.capture_timeouts, 0);
    assert_ne!(status.inference, InferenceState::Stopped);
}

/// Face A in frames 1 and 2, then a capture timeout (`fire`), then face B
/// in frame 3, held in the detector until frame 4 is there so that no
/// timeout's pair can replace frame 3's: frame 3 as sent.
fn frame_three_after_a_timeout(frame_wait: FrameWait, fire: impl FnOnce(&mut Harness)) -> Sent {
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 2 => one(face_a()),
            _ => Step::Hold([Some(face_b()), None]),
        }),
        limits: Limits {
            capture_timeout: Duration::from_millis(50),
            output_limit: Duration::from_secs(60),
        },
        frame_wait,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.detector.wait_frame(1);
    harness.deliver(2, 100);
    harness.detector.wait_frame(2);
    // Every timeout before frame 2 was counted before its detection began.
    let before = harness.status_now().capture_timeouts;
    fire(&mut harness);
    harness.wait_status(|status| status.capture_timeouts > before);
    // A waited timeout's capture time is the clock's, still frame 2's, so
    // frame 3 at 200 is inside the grace period either way.
    harness.deliver(3, 200);
    harness.detector.wait_held(1);
    harness.deliver(4, 210);
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(3));
    // `Holding` while face A is remembered, `Covered` once it is forgotten.
    assert_eq!(bare_pixels(&sent, 3, face_b()), 0, "{sent:?}");
    sent
}

/// A capture timeout the test publishes (`Harness::fail`) is not one the
/// loop waited for: the publisher starts a new capture generation, which
/// forgets the faces the policy remembered, while a waited timeout keeps
/// them. So a test that fires its timeout by hand must not depend on that.
#[test]
fn a_published_timeout_starts_afresh_and_a_waited_one_keeps_what_it_remembered() {
    let waited = frame_three_after_a_timeout(FrameWait::Real, |_| {});
    assert_eq!(bare_pixels(&waited, 3, face_a()), 0, "face A was forgotten");
    let published = frame_three_after_a_timeout(FrameWait::Quiet, |harness| harness.fail(TIMEOUT));
    assert_eq!(
        bare_pixels(&published, 3, face_a()),
        144,
        "face A was remembered"
    );
}

/// Finds face A once in every frame but frame `crowded`, where it finds
/// one face more than the tracker takes, so the tracker refuses that frame,
/// and says on `seen` that it got there.
struct Crowd {
    crowded: u32,
    seen: mpsc::Sender<()>,
    out: Vec<Detection>,
}

/// [`Crowd`], with frames 3 and 4 waiting at a gate each first.
struct GatedCrowd {
    crowd: Crowd,
    gates: [Gate; 2],
}

impl Detect for GatedCrowd {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        let n = frame.row(0).and_then(frame_number).unwrap_or(0);
        if let Some(gate) = n.checked_sub(3).and_then(|k| self.gates.get(k as usize)) {
            gate.wait();
        }
        self.crowd.detect(frame)
    }
}

impl Detect for Crowd {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        let n = frame.row(0).and_then(frame_number).unwrap_or(0);
        let faces = if n == self.crowded {
            let _ = self.seen.send(());
            garim_core::CoverPolicy::MAX_FACES + 1
        } else {
            1
        };
        self.out.clear();
        self.out
            .extend(std::iter::repeat_n(detection(face_a()), faces));
        Ok(&self.out)
    }
}

#[test]
fn a_capture_timeout_keeps_the_neutral_window_of_a_refused_frame() {
    // Catches a timeout that resets the policy: the window would end and
    // frame 3's face be covered at once.
    let (seen, refused) = mpsc::channel();
    let gates = [Gate::default(), Gate::default()];
    let held = gates.clone();
    let make = move || {
        Ok(GatedCrowd {
            crowd: Crowd {
                crowded: 2,
                seen: seen.clone(),
                out: Vec::with_capacity(garim_core::CoverPolicy::MAX_FACES + 1),
            },
            gates: held.clone(),
        })
    };
    let mut harness = Setup {
        // Real timeouts, which keep the generation, are what the test waits
        // for after frame 2. The window itself is in scripted capture time,
        // so this value moves it not at all.
        limits: Limits {
            capture_timeout: Duration::from_millis(250),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    }
    .start_with_detector(make);
    let _opens = Opens::of(gates.clone());
    // Refused: the policy's neutral window runs to 100 ms + the grace period.
    harness.deliver(2, 100);
    refused.recv_timeout(GUARD).unwrap();
    // Frame 2 is planned before anything the inference thread takes after
    // it. Its pair need not be sent: a later pair may replace it in the
    // mailbox. Of the frames sent from here on, at most two are capture
    // errors from before frame 2 (one the output thread had taken, one
    // waiting in the mailbox; the start-up frame only in place of the
    // first), so the third is a timeout of the camera's silence after it.
    harness.skip_sent();
    for _ in 0..3 {
        harness.next_matching(|sent| sent.fallback.is_none() && is_neutral(sent));
    }
    // The same generation, inside the window. Frame 4 waits in the
    // detector while pair 3 is sent, so no timeout's pair can replace it.
    harness.deliver(3, 300);
    gates[0].wait_entered();
    harness.deliver(4, 310);
    gates[0].open();
    let sent = harness.next_matching(|sent| {
        sent.fallback == Some(Fallback::NeutralPolicy) || frame_number(&sent.bytes) == Some(3)
    });
    assert!(is_neutral(&sent), "{sent:?}");
    gates[1].open();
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
        frame_wait: FrameWait::Quiet,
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
        frame_wait: FrameWait::Quiet,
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

/// Real capture timeouts after the last pair, while the clock reads 1000,
/// leave the open gap as it was: one restarted there would be 500 ms long
/// at the stop (bucket 0), and one closed there would count a gap more.
/// Frame 2 is released after frame 1 was sent; a timeout's pair may replace
/// pair 2, and either way the last pair sent is captured at 10 ms or before.
#[test]
fn a_capture_timeout_neither_closes_nor_restarts_an_open_gap() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    hold_frame_one(&mut harness);
    let before = harness.status_now().capture_timeouts;
    harness.detector.release();
    // Records come out in order: once frame 2 is seen sent covered, pair 2
    // was taken and its age read while the clock still read 10 ms; once a
    // neutral frame is seen instead, a timeout's pair replaced pair 2 and
    // it was never taken. Either way pair 2 is settled before the clock
    // moves.
    harness.next_matching(|sent| {
        (frame_number(&sent.bytes) == Some(2) && covered(sent, 2, face_a())) || is_neutral(sent)
    });
    harness.wait_status(|status| status.capture_timeouts > before);
    harness.set_clock(1000);
    let at_1000 = harness.status_now().capture_timeouts;
    harness.wait_status(|status| status.capture_timeouts >= at_1000 + 2);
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
        frame_wait: FrameWait::Quiet,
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
    // Frame 2 is sent again until it is older than the bound by its
    // capture; the frames sent again are frame 2's, never frame 3's.
    harness.set_clock(600 + 1001);
    harness.skip_sent();
    harness.next_matching(is_neutral);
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
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.deliver(2, 100);
    harness.detector.wait_frame(2);
    harness.skip_sent();
    // A frame sent again before the panic may come first; none after it.
    harness.next_matching(is_neutral);
    assert!(
        !harness.next_resent().1,
        "frame 1 was sent again after the panic"
    );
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
    for face_lost in [StrongBlur, WholeFrameCover, ShowAsIs] {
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
    let before = harness.send(1, 0);
    assert!(covered(&before, 1, face_a()), "{before:?}");
    assert!(!filled(&before, face_a(), CHECKER_MEAN));
    let mut changed = settings(FaceLostSetting::StrongBlur);
    changed.render.mosaic = MosaicSize::Coarse;
    harness.pipeline().set_settings(changed);
    assert!(filled(&harness.send(2, 100), face_a(), CHECKER_MEAN));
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
    // A step that returns after the stop makes the thread leave its loop
    // and drop its models.
    harness.detector.wait_alive(0);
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
        || -> Result<ScriptedLandmarker, StageError> { Err(POSE_RESTART) },
        || -> Result<garim_vision::Segmenter, StageError> { Err(SEGMENT_FATAL) },
        std::sync::Arc::new(garim_app::pipeline::SegmenterChoice::new(
            garim_vision::SegmenterKind::Landscape,
        )),
        ScriptedGate::default(),
        |_| -> Result<ScriptedCover, StageError> { Err(RENDER_RESTART) },
        settings(FaceLostSetting::StrongBlur),
        limits,
        PolicyConfig::default(),
        std::sync::Arc::new(|| at(0)),
        Preview::Off,
    );
    assert_eq!(started.err(), Some(OUTPUT_FATAL));
}

/// A refresh of zero would make the output thread send its last frame
/// again without waiting.
#[test]
fn start_refuses_limits_whose_refresh_is_zero() {
    let capture = FakeCapture::new();
    let (_camera, mut receivers) = open_fake(&capture, size(), std::num::NonZeroU8::MIN).unwrap();
    let limits = Limits {
        capture_timeout: Duration::from_nanos(1),
        output_limit: Duration::from_nanos(2),
    };
    assert_eq!(limits.refresh(), Duration::ZERO);
    let started = Pipeline::start(
        receivers.remove(0),
        size(),
        || garim_vcam::fake::FakeCamera::new(size()).map_err(|_| OUTPUT_FATAL),
        || -> Result<ScriptedDetector, StageError> { Err(DETECT_RESTART) },
        || -> Result<ScriptedLandmarker, StageError> { Err(POSE_RESTART) },
        || -> Result<garim_vision::Segmenter, StageError> { Err(SEGMENT_FATAL) },
        std::sync::Arc::new(garim_app::pipeline::SegmenterChoice::new(
            garim_vision::SegmenterKind::Landscape,
        )),
        ScriptedGate::default(),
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

/// The frames of `sequence()`, numbered from 1, on which B is detected and
/// does not count yet: B is first seen after A's track was confirmed (A's
/// first four frames). See [`frames_of_b_not_counting_in`].
fn frames_of_b_not_counting() -> std::ops::Range<u32> {
    frames_of_b_not_counting_in(&sequence())
}

/// The frames of `frames` (each frame's time and faces A and B), numbered
/// from 1, from B's first detection up to the frame on which the tracker
/// confirms B's own track, once its detections span 0.3 s (three or more,
/// with no two frames missed in a row; the scripts' B frames are
/// consecutive). For a script in which B is first seen after A's track was
/// confirmed, B does not count on these frames.
fn frames_of_b_not_counting_in(
    frames: &[(u64, [Option<garim_core::PixelRect>; 2])],
) -> std::ops::Range<u32> {
    let with_b =
        |(_, (_, [_, b])): &(usize, &(u64, [Option<garim_core::PixelRect>; 2]))| b.is_some();
    let mut b_frames = frames.iter().enumerate().filter(with_b);
    let (first, (first_time, _)) = b_frames.next().expect("B in the script");
    let confirming = b_frames.find(|(_, (time, _))| time - first_time >= 300);
    let (confirmed, _) = confirming.expect("B confirmed in the script");
    let number = |index: usize| u32::try_from(index).unwrap() + 1;
    number(first)..number(confirmed)
}

/// "Required" excludes one case: B before its track is confirmed, a face
/// that does not count (ADR-0004's second amendment of 2026-12-20), which is
/// left uncovered beside A on those frames.
#[test]
fn scripted_sequences_keep_every_required_face_covered_under_each_face_lost_setting() {
    use FaceLostSetting::*;
    let grace = PolicyConfig::default().grace_period().as_millis() as u64;
    let not_counting = frames_of_b_not_counting();
    assert!(!not_counting.is_empty(), "the script shows B not counting");
    for face_lost in [StrongBlur, WholeFrameCover, ShowAsIs] {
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
            if not_counting.contains(&n) {
                let bare_b = bare_pixels(&sent, n, face_b());
                assert_eq!(bare_b, pixel_count(face_b()), "{face_lost:?}, frame {n}");
            }
            for (seen, face) in last_seen.iter().zip([face_a(), face_b()]) {
                let Some(seen) = seen else { continue };
                if not_counting.contains(&n) && face == face_b() {
                    continue;
                }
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
fn a_detector_that_fails_every_run_is_given_up_and_every_frame_is_neutral() {
    let mut harness = Setup {
        detect: script(|_| Step::Fail(DETECT_RETRY)),
        ..Setup::default()
    }
    .start();
    harness.next();
    // Frame n is the n-th failure; no later frame is delivered before the
    // status is read, so a copy read after frame 29 was sent cannot hold a
    // 30th.
    for n in 1..30 {
        assert!(
            is_neutral(&harness.send(n, 100 * u64::from(n))),
            "frame {n}"
        );
        assert_eq!(harness.status_now().detector_gone, None, "frame {n}");
    }
    assert!(is_neutral(&harness.send(30, 3_000)));
    let status = harness.wait_status(|status| status.detector_gone.is_some());
    assert_eq!(status.detector_gone, Some(DETECT_RETRY));
    assert_eq!(status.inference, InferenceState::Failed(DETECT_RETRY));
    for n in 31..=40 {
        assert!(
            is_neutral(&harness.send(n, 100 * u64::from(n))),
            "frame {n}"
        );
    }
    let status = harness.status_now();
    assert_eq!(status.detector_gone, Some(DETECT_RETRY));
    assert!(status.running, "the loop itself stopped");
}

#[test]
fn a_detector_that_finds_nothing_is_never_given_up() {
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=60 {
        harness.send(n, 100 * u64::from(n));
    }
    let status = harness.wait_status(|status| status.sent == 61);
    assert_eq!(status.detector_gone, None);
    assert_eq!(status.inference, InferenceState::Running);
    assert!(status.running);
}

#[test]
fn a_loop_standing_on_a_gone_camera_is_not_given_up() {
    // Real capture timeouts every 50 ms, then a camera not found: no frame
    // reaches the detector, and none of it counts.
    let mut harness = Setup {
        limits: TIMING_OUT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.wait_status(|status| status.capture_timeouts >= 40);
    harness.fail(NOT_FOUND);
    harness.wait_status(|status| status.capture_standing == Some(CaptureErrorKind::NotFound));
    let status = harness.wait_status(|status| status.capture_timeouts >= 45);
    assert_eq!(status.detector_gone, None);
    assert!(status.running);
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
    let sent = harness.send(2, 100);
    assert_eq!((sent.policy, sent.fallback), (PolicyOutput::Covered, None));
    assert_eq!(bare_pixels(&sent, 2, beside), 0);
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

// Under the default `PACED` limits: no watchdog frame comes within the
// guard, so the first sent frame is the start-up neutral frame.
#[test]
fn a_previewed_harness_has_the_start_up_frames_picture() {
    let mut harness = previewed().start();
    assert!(is_neutral(&harness.next()));
    let image = harness
        .take_preview()
        .expect("no picture of the start-up frame");
    assert_eq!(image.policy(), PolicyOutput::Neutral);
}

// Under the default `PACED` limits, as above. Why the harness asks for
// pictures before the loop can send: a frame sent before `want(true)` has
// no picture.
#[test]
fn a_preview_wanted_after_the_start_up_frame_has_no_picture_of_it() {
    let mut harness = Setup {
        preview_wanted_late: true,
        ..previewed()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    assert!(harness.take_preview().is_none());
    harness.preview.as_ref().unwrap().want(true);
    harness.send(1, 0);
    assert!(harness.take_preview().is_some());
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
        frame_wait: FrameWait::Quiet,
        ..previewed()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    harness.wait_status(|status| status.inference == InferenceState::Running);
    harness.deliver(2, 100);
    harness.detector.wait_held(1);
    // Frame 1 is sent again until it is older than the bound by its
    // capture; then the neutral frame.
    harness.set_clock(1001);
    // Set only by the output thread, after its neutral frame.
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
    // Real timeouts are the point here. Frame 2 waits in the detector
    // while pair 1 is sent, so no timeout's pair can replace it.
    let mut harness = standing_not_found(Setup {
        detect: script(held_frames),
        ..Setup::default()
    });
    hold_frame_one(&mut harness);
    harness.detector.release();
    // Timeouts follow the frames and must not bring the error back.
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

/// Stops `pipeline` on a helper thread and fails unless the stop returns
/// within [`GUARD`].
fn stop_within_guard(pipeline: Pipeline) {
    let (done, stopped) = mpsc::channel();
    std::thread::spawn(move || {
        pipeline.stop();
        let _ = done.send(());
    });
    stopped
        .recv_timeout(GUARD)
        .expect("the stop waited out the capture timeout");
}

#[test]
fn asking_a_loop_to_stop_ends_its_output_thread_without_a_join() {
    let mut harness = Setup::default().start();
    harness.send(1, 0);
    harness.pipeline().request_stop();
    // PACED limits: no watchdog frame or capture timeout comes within the
    // guard, so only the request can end the output thread.
    harness.wait_status(|status| !status.running);
    harness.pipeline().request_stop();
    // The feed closes, which ends the inference thread's read; the join
    // would otherwise wait out the capture timeout.
    drop(harness.capture.take());
    stop_within_guard(harness.pipeline.take().unwrap());
}

#[test]
fn asking_a_loop_to_stop_before_its_output_starts_sends_at_most_the_start_neutral_frame() {
    let gate = Gate::default();
    let waits = gate.clone();
    // `start_loop` scripts the virtual camera inside `make_camera`, on the
    // output thread: the gate holds that thread before its loop.
    let (pipeline, mut feed) = Setup {
        camera: Box::new(move |_| waits.wait()),
        ..Setup::default()
    }
    .start_loop()
    .unwrap();
    let _opens = Opens::of([gate.clone()]);
    gate.wait_entered();
    pipeline.request_stop();
    gate.open();
    let status = pipeline
        .wait_for_status(|status| !status.running, GUARD, 400)
        .expect("the output thread did not end");
    assert!(status.sent <= 1, "{status:?}");
    let observer = feed.observer();
    for n in 0..observer.sent() {
        assert!(is_neutral(&observer.record(n).unwrap()), "frame {n}");
    }
    feed.close();
    stop_within_guard(pipeline);
}

#[test]
fn a_loop_inside_its_capture_read_leaves_at_the_feeds_close_once_asked_to_stop() {
    let mut harness = Setup::default().start();
    harness.send(1, 0);
    let handle = harness.pipeline().status_handle();
    harness.pipeline().request_stop();
    // The inference thread is normally inside its read of the capture,
    // which the request does not wake; the feed's close does. It may also
    // not be back at its check yet when the flag lands. Either way it
    // hands nothing over: what it reads then is the stop, not a capture
    // error. Waited for before `stop`, whose own flag would otherwise race
    // the read.
    drop(harness.capture.take());
    let status = harness.wait_status(|status| {
        status.inference == InferenceState::Stopped || status.capture_standing.is_some()
    });
    assert_eq!(status.capture, None, "the stop read as a capture error");
    assert_eq!(status.capture_standing, None);
    stop_within_guard(harness.pipeline.take().unwrap());
    assert_eq!(handle.status().capture, None);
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

// --- a late loop: a late pair, and the last frame sent again (ADR-0004) -----

/// Limits that leave a slow machine most of a second between the steps of
/// a test: frames sent again every 405 ms, capture timeouts 800 ms apart,
/// the neutral frame 900 ms after the last attempt; the bound stays 1 s.
const PATIENT: Limits = Limits {
    capture_timeout: Duration::from_millis(800),
    output_limit: Duration::from_millis(900),
};

/// Limits of seconds for the one test that measures waits in real time:
/// frames sent again 1.8 s after the last attempt, the neutral frame 4 s
/// after it.
const SLOW: Limits = Limits {
    capture_timeout: Duration::from_millis(3900),
    output_limit: Duration::from_secs(4),
};

/// Every frame waits in the detector until the test releases it, then has
/// face A.
fn held_frames(_: u32) -> Step {
    Step::Hold([Some(face_a()), None])
}

/// Sends frame 1, captured at 0, covered, and returns it as sent. Frame 2,
/// captured at 10, is then held in the detector, so neither a pair nor a
/// capture timeout follows and the loop holds frame 1. The detector must
/// hold frames 1 and 2 ([`held_frames`]).
fn hold_frame_one(harness: &mut Harness) -> Sent {
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    harness.deliver(2, 10);
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    harness.detector.wait_held(2);
    // The fake camera has frame 1 before the status counts it, and callers
    // take a snapshot of the status next.
    harness.wait_status(|status| status.published == Some(PolicyOutput::Covered));
    sent
}

/// A loop on `limits` holding frame 1, and frame 1 as sent.
fn holding(limits: Limits) -> (Harness, Sent) {
    let mut harness = Setup {
        detect: script(held_frames),
        limits,
        ..Setup::default()
    }
    .start();
    let sent = hold_frame_one(&mut harness);
    (harness, sent)
}

/// From here on: at most one frame sent again (by a refresh that began
/// before what the test did), then the neutral frame composed for its
/// send, then another frame that is not sent again.
fn expect_hold_ended(harness: &mut Harness) {
    let (mut sent, mut resent) = harness.next_resent();
    if resent {
        (sent, resent) = harness.next_resent();
    }
    assert!(!resent, "frames were still sent again after the hold ended");
    assert!(is_neutral(&sent), "{sent:?}");
    let (sent, resent) = harness.next_resent();
    assert!(!resent, "a frame was sent again after the neutral frame");
    assert!(is_neutral(&sent), "{sent:?}");
}

/// The frames sent from record `from` on that were composed for their send.
fn composed_since(harness: &Harness, from: u64) -> Vec<Sent> {
    (from..harness.observer.sent())
        .filter(|&n| harness.observer.was_resent(n) == Some(false))
        .filter_map(|n| harness.observer.record(n))
        .collect()
}

/// Frame 1, captured at 0, held in the detector until the clock reads
/// `millis`, then released: its pair is that old when taken. Frame 2,
/// captured at `millis`, is delivered before the release, so the detector
/// takes it at once and holds it ([`held_frames`]): no capture timeout's
/// pair follows pair 1 and replaces it before the output thread takes it.
fn release_frame_one_at(harness: &mut Harness, millis: u64) {
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    harness.deliver(2, millis);
    harness.detector.release();
}

#[test]
fn next_matching_says_what_was_sent_when_the_wanted_pair_was_displaced() {
    // Frames 1 and 2 are held in the detector, so no capture timeout fires
    // before the output thread is blocked drawing pair 1. Pair 2 is then put
    // behind it and replaced by the next capture timeout's pair before the
    // output thread can take it: frame 2 is never sent, and the message has
    // to show the replacement.
    let mut harness = Setup {
        detect: script(held_frames),
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    harness.deliver(2, 10);
    harness.detector.release();
    harness.cover.wait_held(1);
    harness.detector.wait_held(2);
    let held = harness.status_now();
    harness.detector.release();
    harness.wait_status(|status| status.capture_timeouts > held.capture_timeouts);
    assert!(harness.status_now().dropped_pairs > held.dropped_pairs);
    // The output thread is still in the cover, so nothing is sent between
    // this and the release: the list starts with pair 1.
    harness.skip_sent();
    harness.cover.release();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2))
    }));
    let payload = outcome.expect_err("frame 2 was sent");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|text| text.to_string()))
        .unwrap();
    assert!(message.starts_with("no sent frame matched"), "{message}");
    assert!(message.contains("dropped_pairs"), "{message}");
    assert!(message.contains("capture_timeouts"), "{message}");
    assert!(message.contains("pool_drops"), "{message}");
    let counter = |name: &str| -> (u64, u64) {
        let (_, rest) = message.split_once(&format!("{name} ")).unwrap();
        let (from, rest) = rest.split_once(" -> ").unwrap();
        let to = rest.split([',', ';']).next().unwrap();
        (from.parse().unwrap(), to.parse().unwrap())
    };
    let (timeouts_from, timeouts_to) = counter("capture_timeouts");
    assert!(timeouts_to > timeouts_from, "{message}");
    let (dropped_from, _) = counter("dropped_pairs");
    assert!(dropped_from >= 1, "{message}");
    let (_, list) = message.split_once("skipped: [").unwrap();
    let entries: Vec<&str> = list.trim_end_matches(']').split(", ").collect();
    let frame_of = |entry: &str| entry.split(' ').next().unwrap_or_default().to_string();
    assert_eq!(frame_of(entries[0]), "#1", "{message}");
    assert!(
        entries[1..].iter().all(|e| frame_of(e) == "none"),
        "{message}"
    );
    assert!(entries.iter().all(|e| frame_of(e) != "#2"), "{message}");
}

/// 마지막 장면에서 멈추기: the freeze, with the cover told to keep its last
/// covered frame.
fn freeze() -> Settings {
    Settings {
        render: RenderSettings {
            keep_covered: true,
            ..render(COLOUR)
        },
        ..settings(FaceLostSetting::Freeze)
    }
}

const FROZEN: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);

/// A detector that, for a frame whose number has a gate, waits at that gate,
/// then answers as `script` says (a `Hold` step answers its faces at once:
/// the gate is the hold).
struct Gated {
    gates: Arc<[Gate; 5]>,
    script: Script<Step>,
    out: Vec<Detection>,
}

impl Detect for Gated {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        let n = frame.row(0).and_then(frame_number).unwrap_or(0);
        if let Some(gate) = self.gates.get(n as usize) {
            gate.wait();
        }
        let faces = match (self.script)(n) {
            Step::Faces(faces) | Step::Hold(faces) => faces,
            Step::Detected(_) | Step::HoldDetected(_) => {
                unreachable!("the gated scripts give boxes")
            }
            Step::Fail(error) => return Err(error),
            Step::Panic => panic!("scripted detector panic"),
        };
        self.out.clear();
        self.out.extend(faces.into_iter().flatten().map(detection));
        Ok(&self.out)
    }
}

/// Gates for frames 0 to 4, those in `open` already open, and a factory of
/// [`Gated`] detectors that share them.
fn gated(
    open: &[usize],
    script: Script<Step>,
) -> (
    Arc<[Gate; 5]>,
    impl FnMut() -> Result<Gated, StageError> + Send + 'static,
) {
    let gates: Arc<[Gate; 5]> = Arc::default();
    for &n in open {
        gates[n].open();
    }
    let shared = Arc::clone(&gates);
    let make = move || {
        Ok(Gated {
            gates: Arc::clone(&shared),
            script: Arc::clone(&script),
            out: Vec::with_capacity(2),
        })
    };
    (gates, make)
}

fn open_all(gates: &[Gate; 5]) {
    for gate in gates {
        gate.open();
    }
}

/// On frame `on`, copies the camera picture into the output, then panics;
/// draws the real cover on every other frame.
struct WritesThenPanics<C = FrameCover> {
    inner: C,
    on: u32,
}

impl<C: Cover> Cover for WritesThenPanics<C> {
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let frame = input.frame();
        if frame.row(0).and_then(frame_number) != Some(self.on) {
            return self.inner.cover(input, out);
        }
        copy_camera_rows(&frame, &mut out);
        panic!("scripted cover panic after writing the picture");
    }

    fn forget_mask_poses(&mut self) {
        self.inner.forget_mask_poses();
    }
}

fn real_cover(render: RenderSettings) -> Result<FrameCover, StageError> {
    real_cover_of(size(), render)
}

// Part 1: a late pair.

#[test]
fn a_pair_older_than_the_watchdog_but_inside_the_bound_is_sent_covered() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    release_frame_one_at(&mut harness, 500);
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
}

#[test]
fn a_late_pair_sent_counts_in_sent_late() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    release_frame_one_at(&mut harness, 500);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    let status = harness.wait_status(|status| status.timing.sent_late == 1);
    assert_eq!(status.late, 1);
    assert_eq!(status.timing.late_ages, [1, 0, 0]);
}

#[test]
fn a_pair_exactly_at_the_bound_is_sent_and_one_millisecond_older_is_not() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    release_frame_one_at(&mut harness, 1000);
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    // Frame 2, captured at 1000, is already held in the detector. Frame 3
    // is delivered before its release (which moves the clock to one
    // millisecond past frame 2's bound) and is then taken and held, so no
    // capture timeout's pair follows pair 2 and replaces it before the
    // output thread takes it.
    harness.detector.wait_held(2);
    harness.deliver(3, 1000 + 1001);
    let from = harness.observer.sent();
    harness.detector.release();
    harness.wait_status(|status| status.late == 2);
    let late = composed_since(&harness, from);
    assert!(late.iter().all(|sent| frame_number(&sent.bytes) != Some(2)));
}

#[test]
fn a_pair_that_turns_older_than_the_bound_while_drawn_is_not_sent() {
    let mut harness = Setup {
        cover: script(|n| {
            if n <= 2 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    // Older than the output limit while drawn, inside the bound: sent.
    harness.deliver(1, 0);
    harness.cover.wait_held(1);
    harness.set_clock(950);
    harness.skip_sent();
    harness.cover.release();
    let sent = harness.next();
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    // Older than the bound while drawn: the neutral frame.
    harness.deliver(2, 1000);
    harness.cover.wait_held(2);
    harness.set_clock(1000 + 1001);
    harness.skip_sent();
    harness.cover.release();
    let sent = harness.next_composed();
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.fallback, Some(Fallback::CoverFailed(OUTPUT_RETRY)));
}

#[test]
fn a_late_freeze_pair_never_sends_a_kept_frame_older_than_the_freeze_bound() {
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 2 => one(face_a()),
            4 => Step::Hold([None, None]),
            _ => NOTHING,
        }),
        settings: freeze(),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    harness.send(2, 33);
    assert_eq!(harness.send(3, 66).policy, PolicyOutput::Holding);
    harness.deliver(4, 700);
    harness.detector.wait_held(1);
    // Older than the output limit, inside the bound.
    harness.set_clock(700 + 950);
    let from = harness.observer.sent();
    harness.detector.release();
    harness.wait_status(|status| status.late == 1);
    let frozen = composed_since(&harness, from);
    assert!(
        frozen.iter().all(|sent| sent.policy != FROZEN),
        "{frozen:?}"
    );
}

#[test]
fn a_show_as_is_pair_planned_before_the_setting_was_turned_off_is_not_sent_late() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 3 {
                Step::Hold([None, None])
            } else {
                NOTHING
            }
        }),
        settings: settings(FaceLostSetting::ShowAsIs),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    let shown = harness.send(2, 600);
    assert_eq!(
        shown.policy,
        PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs)
    );
    harness.deliver(3, 700);
    harness.detector.wait_held(1);
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    harness.set_clock(700 + 950);
    let from = harness.observer.sent();
    harness.detector.release();
    harness.wait_status(|status| status.late == 1);
    for sent in composed_since(&harness, from) {
        assert_eq!(bare_pixels(&sent, 3, whole_frame()), 0, "{sent:?}");
    }
}

/// A loop on [`PATIENT`] that sent frame 1 covered, so it holds it, and
/// then draws frame 2, captured at 10, in a cover that waits.
fn drawing_frame_two(detect: Script<Step>) -> Harness {
    let mut harness = Setup {
        detect,
        cover: script(|n| {
            if n == 2 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    assert!(covered(&harness.send(1, 0), 1, face_a()));
    harness.deliver(2, 10);
    harness.cover.wait_held(1);
    harness
}

/// What waits in the mailbox behind frame 2 is older than the bound once
/// the clock moves to 1110; frame 2 then turns too old while drawn, which
/// is the one late pair. The next frame is the waiting one's.
fn release_past_the_bound(harness: &mut Harness) -> Sent {
    harness.set_clock(1110);
    harness.skip_sent();
    harness.cover.release();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.fallback, Some(Fallback::CoverFailed(OUTPUT_RETRY)));
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
    assert!(!harness.next_resent().1, "a frame was sent again");
    sent
}

#[test]
fn a_late_capture_error_is_neutral_at_once() {
    let mut harness = drawing_frame_two(script(|_| one(face_a())));
    harness.fail(TIMEOUT);
    harness.wait_status(|status| status.capture == Some(TIMEOUT));
    release_past_the_bound(&mut harness);
    let status = harness.status_now();
    assert_eq!((status.late, status.timing.late_ages), (1, [0; 3]));
}

#[test]
fn a_late_policy_neutral_is_neutral_at_once() {
    let mut harness = drawing_frame_two(script(|n| match n {
        3 => Step::Fail(DETECT_RETRY),
        _ => one(face_a()),
    }));
    harness.deliver(3, 20);
    harness.detector.wait_frame(3);
    let sent = release_past_the_bound(&mut harness);
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy));
    let status = harness.status_now();
    assert_eq!((status.late, status.timing.late_ages), (1, [0; 3]));
}

#[test]
fn a_detector_restart_is_neutral_at_once_and_ends_the_hold() {
    let (gates, make) = gated(
        &[],
        script(|n| match n {
            2 => Step::Fail(DETECT_RESTART),
            _ => one(face_a()),
        }),
    );
    let mut harness = Setup {
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start_with_detector(make);
    let _opens = Opens::of(gates.iter().cloned());
    harness.deliver(1, 0);
    gates[1].wait_entered();
    harness.deliver(2, 10);
    gates[1].open();
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(harness.next_resent().1, "frame 1 was not held");
    gates[2].open();
    let sent = harness.next_composed();
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy));
    assert!(
        !harness.next_resent().1,
        "a frame was sent again after the restart"
    );
    open_all(&gates);
}

#[test]
fn a_device_reopen_gap_sends_neutral_at_the_first_capture_error() {
    let mut harness = Setup {
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    // Nothing more is delivered: the capture times out (published here, as
    // the claim reads neither the generation nor the hook; nothing waits to
    // be displaced once frame 1 was sent).
    harness.fail(TIMEOUT);
    let sent = harness.next_composed();
    assert!(is_neutral(&sent), "{sent:?}");
    assert!(
        !harness.next_resent().1,
        "a frame was sent again after the error"
    );
    harness.wait_status(|status| status.capture == Some(TIMEOUT));
}

// Part 2: the hold.

#[test]
fn a_quiet_loop_sends_the_last_frame_again_inside_the_drivers_window() {
    let (mut harness, _) = holding(WATCHDOG);
    for _ in 0..3 {
        let (sent, resent) = harness.next_resent();
        assert!(resent, "{sent:?}");
        assert_eq!(frame_number(&sent.bytes), Some(1));
    }
}

#[test]
fn a_held_frame_is_byte_for_byte_the_last_sent_one() {
    let (mut harness, first) = holding(WATCHDOG);
    let (sent, resent) = harness.next_resent();
    assert!(resent);
    assert_eq!(sent, first, "not frame 1 as it was sent");
}

#[test]
fn the_hold_ends_exactly_at_the_bound() {
    let (mut harness, _) = holding(WATCHDOG);
    harness.set_clock(1000);
    harness.skip_sent();
    for _ in 0..2 {
        assert!(
            harness.next_resent().1,
            "frame 1 was not sent again at the bound"
        );
    }
    harness.set_clock(1001);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
}

/// Face A alone on frames 1 to 11, 33 ms apart, so the tracker confirms it
/// on frame 11; face B first seen beside it on frame 12, after A closed the
/// exemption, so B does not count (ADR-0004's second amendment of
/// 2026-12-20); frame 13 and later wait in the detector.
fn b_first_seen_on_frame_12(n: u32) -> Step {
    let both = [Some(face_a()), Some(face_b())];
    match n {
        ..=11 => one(face_a()),
        12 => Step::Faces(both),
        _ => Step::Hold(both),
    }
}

/// A frame with a face that does not count, uncovered, is an ordinary
/// `Covered` frame for the hold: a late loop sends it again until it is
/// older than the hold bound by its capture, and not after.
#[test]
fn a_frame_with_a_face_that_does_not_count_may_be_sent_again_only_within_the_hold_bound() {
    let mut harness = Setup {
        detect: script(b_first_seen_on_frame_12),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    for n in 1..=12 {
        harness.deliver(n, 33 * u64::from(n - 1));
        harness.next_matching(|sent| frame_number(&sent.bytes) == Some(n));
    }
    let captured = 33 * 11;
    let whole_b = pixel_count(face_b());
    harness.deliver(13, captured + 33);
    // Frame 13 is the first frame the detector holds.
    harness.detector.wait_held(1);
    let bound = u64::try_from(WATCHDOG.hold_bound().as_millis()).unwrap();
    harness.set_clock(captured + bound);
    harness.skip_sent();
    for _ in 0..2 {
        let (sent, resent) = harness.next_resent();
        assert!(resent, "frame 12 was not sent again at the bound: {sent:?}");
        assert_eq!(frame_number(&sent.bytes), Some(12));
        assert_eq!(sent.policy, PolicyOutput::Covered);
        assert_eq!(bare_pixels(&sent, 12, face_a()), 0);
        assert_eq!(
            bare_pixels(&sent, 12, face_b()),
            whole_b,
            "B is not wholly bare"
        );
    }
    harness.set_clock(captured + bound + 1);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

/// The pixels of `area`: what `bare_pixels` counts there when none of them
/// is covered.
fn pixel_count(area: garim_core::PixelRect) -> usize {
    usize::try_from(area.width * area.height).unwrap()
}

/// The camera says nothing while the detector is stuck in a run: no
/// capture error reaches the output, because only the inference thread
/// reads the capture, so the hold runs on and ends at the bound.
#[test]
fn a_silent_camera_behind_a_stuck_detector_holds_only_to_the_bound() {
    let (mut harness, _) = holding(WATCHDOG);
    harness.set_clock(500);
    harness.skip_sent();
    for _ in 0..2 {
        assert!(harness.next_resent().1, "frame 1 was not sent again");
    }
    harness.set_clock(1001);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
    let status = harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    assert_eq!(status.capture, None, "a capture error reached the output");
}

/// A panic inside the transport's resend is an output error that retrying
/// may fix: the hold ends, the next frame is neutral, and the output
/// thread runs on and sends the next pair.
#[test]
fn a_resend_that_panics_ends_the_hold_and_the_loop_runs_on() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: WATCHDOG,
            frame_wait: FrameWait::Quiet,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    driver.set_resend_panics(true);
    let status = harness.wait_status(|status| status.output == Some(OUTPUT_RETRY));
    assert!(status.running);
    driver.set_resend_panics(false);
    harness.skip_sent();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
    assert!(!harness.next_resent().1, "frame 1 was sent again");
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    assert!(covered(&sent, 2, face_a()), "{sent:?}");
    assert!(harness.status_now().running);
}

#[test]
fn a_held_frame_keeps_its_capture_time_across_resends() {
    let (mut harness, _) = holding(WATCHDOG);
    harness.set_clock(900);
    harness.skip_sent();
    for _ in 0..2 {
        assert!(harness.next_resent().1);
    }
    harness.set_clock(1001);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

#[test]
fn the_hold_of_a_pair_sent_late_ends_at_its_capture_plus_the_bound() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    harness.deliver(1, 0);
    harness.detector.wait_held(1);
    // Frame 2 waits in the camera while frame 1 is taken 500 ms old.
    harness.deliver(2, 500);
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    harness.detector.wait_held(2);
    harness.set_clock(1000);
    harness.skip_sent();
    for _ in 0..2 {
        assert!(
            harness.next_resent().1,
            "frame 1 was not sent again at the bound"
        );
    }
    harness.set_clock(1001);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

#[test]
fn resends_continue_until_the_clock_passes_the_bound() {
    let (mut harness, _) = holding(WATCHDOG);
    for _ in 0..4 {
        let (sent, resent) = harness.next_resent();
        assert!(resent && !is_neutral(&sent), "{sent:?}");
    }
    harness.set_clock(1001);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

/// The one test that measures a wait in real time: a frame that may not be
/// held (the kept frame of the freeze) is refused at the first refresh,
/// 1.8 s after it was sent, and the neutral frame is due only at the limit,
/// 4 s after it. The next frame composed is that neutral frame, and it
/// comes at least 2.9 s after the test saw frame 4 sent: the instant is
/// taken when the send is seen, not when the test gets round to waiting,
/// so a slow test thread only lengthens the time measured. The test fails
/// wrongly only if seeing frame 4 lags its send by more than 1.1 s, and
/// passes wrongly only if a neutral frame at the refresh were seen more
/// than 1.1 s late.
#[test]
fn a_refused_hold_sends_no_neutral_before_the_limit() {
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 2 => one(face_a()),
            5 => Step::Hold([None, None]),
            _ => NOTHING,
        }),
        settings: freeze(),
        limits: SLOW,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    harness.send(2, 33);
    harness.send(3, 66);
    assert_eq!(harness.send(4, 700).policy, FROZEN);
    let seen_sent = Instant::now();
    harness.deliver(5, 733);
    harness.detector.wait_held(1);
    // The start-up frame and frames 1 to 4, each written to the status.
    let before = harness.wait_status(|status| status.sent == 5);
    let next = harness.wait_status(|status| status.composed_frames != before.composed_frames);
    let waited = seen_sent.elapsed();
    assert!(
        waited >= Duration::from_millis(2900),
        "something was composed {waited:?} after frame 4"
    );
    assert_eq!(next.composed_frames, before.composed_frames + 1);
    assert_eq!(next.composed, Some(PolicyOutput::Neutral));
    assert_eq!(next.timing.resent, before.timing.resent);
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
    harness.detector.release();
}

#[test]
fn a_hold_does_not_read_as_a_stopped_loop() {
    let (harness, _) = holding(WATCHDOG);
    let before = harness.status_now().composed_frames;
    harness.wait_status(|status| {
        status.composed_frames >= before + 3 && status.published == Some(PolicyOutput::Covered)
    });
}

#[test]
fn nothing_is_held_after_a_cover_panic() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start_with_cover(|render| {
        Ok(WritesThenPanics {
            inner: real_cover(render)?,
            on: 2,
        })
    });
    hold_frame_one(&mut harness);
    harness.deliver(3, 20);
    harness.detector.release();
    // Every frame sent again is frame 1 as it was sent; none is frame 2's
    // picture, which the cover wrote before it panicked.
    let mut composed = None;
    for _ in 0..40 {
        let (sent, resent) = harness.next_resent();
        if !resent {
            composed = Some(sent);
            break;
        }
        assert_eq!(frame_number(&sent.bytes), Some(1), "{sent:?}");
    }
    let sent = composed.expect("frame 1 was still sent again");
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(bare_pixels(&sent, 2, whole_frame()), 0);
    assert!(!harness.next_resent().1, "a frame was sent again");
    harness.detector.wait_held(3);
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(3));
    assert!(covered(&sent, 3, face_a()), "{sent:?}");
}

/// What a draw of the cover returns in these tests. Only `Retry` is pinned:
/// what a draw's `Restart` should do to the cover is not decided.
const DRAW_FAILED: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Retry,
};

/// A draw that returns an error after the camera picture is already in the
/// output sends the neutral frame for that frame, with no camera pixel, and
/// keeps the cover for the next frame. Only a `Retry` error is pinned.
#[test]
fn a_cover_that_fails_after_copying_the_camera_picture_sends_the_neutral_frame() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 3 {
                CoverStep::CopyThenFail(DRAW_FAILED)
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=2 {
        let sent = harness.send(n, 100 * u64::from(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    let builds = harness.cover.builds();
    // The cover wrote frame 3's camera picture into the output before it
    // failed: none of it may go out. The tag and pixel checks overlap
    // `is_neutral` on purpose, so each part of the rule fails by name.
    let sent = harness.send(3, 300);
    assert_eq!(sent.fallback, Some(Fallback::CoverFailed(DRAW_FAILED)));
    assert_ne!(frame_number(&sent.bytes), Some(3), "{sent:?}");
    assert_eq!(bare_pixels(&sent, 3, whole_frame()), 0);
    assert!(is_neutral(&sent), "{sent:?}");
    let sent = harness.send(4, 400);
    assert!(covered(&sent, 4, face_a()), "{sent:?}");
    // A draw error keeps the cover, unlike a panic.
    assert_eq!(harness.cover.builds(), builds);
}

/// The window never shows the camera picture a failed draw left in the
/// output: its preview is the neutral frame that was sent.
#[test]
fn the_preview_of_a_cover_error_is_the_neutral_frame() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == 2 {
                CoverStep::CopyThenFail(DRAW_FAILED)
            } else {
                CoverStep::Draw
            }
        }),
        ..previewed()
    }
    .start();
    harness.next();
    let sent = harness.send(1, 0);
    assert!(covered(&sent, 1, face_a()), "{sent:?}");
    assert!(harness.take_preview().is_some());
    let sent = harness.send(2, 100);
    assert_eq!(sent.fallback, Some(Fallback::CoverFailed(DRAW_FAILED)));
    // The preview is checked before the sent frame's bytes, so a camera
    // pixel that reaches both fails on the preview's own assertion.
    let shown = preview_of(&mut harness, PolicyOutput::Neutral);
    assert_eq!(bare_pixels(&shown, 2, whole_frame()), 0);
    assert!(is_neutral(&shown));
    assert_eq!(shown.bytes, sent.bytes);
    assert!(is_neutral(&sent), "{sent:?}");
}

/// The neutral frame a draw error sends is not held: the output thread sends
/// nothing again from it, and the next frame is the neutral frame composed
/// anew. The rule is guarded twice in the output
/// thread (where a sent frame is noted, and where a hold is allowed), so
/// this test fails only when both guards are gone.
#[test]
fn nothing_is_held_after_a_cover_error() {
    let mut harness = Setup {
        detect: script(held_frames),
        cover: script(|n| {
            if n == 2 {
                CoverStep::CopyThenFail(DRAW_FAILED)
            } else {
                CoverStep::Draw
            }
        }),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    hold_frame_one(&mut harness);
    harness.deliver(3, 20);
    harness.detector.release();
    // Frame 1 may be sent again until frame 2 is composed; frame 2's
    // picture, which the cover wrote before it failed, never is.
    let mut composed = None;
    for _ in 0..40 {
        let (sent, resent) = harness.next_resent();
        if !resent {
            composed = Some(sent);
            break;
        }
        assert_eq!(frame_number(&sent.bytes), Some(1), "{sent:?}");
    }
    let sent = composed.expect("frame 1 was still sent again");
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.fallback, Some(Fallback::CoverFailed(DRAW_FAILED)));
    assert_eq!(bare_pixels(&sent, 2, whole_frame()), 0);
    let (sent, resent) = harness.next_resent();
    assert!(!resent, "a frame was sent again");
    assert!(is_neutral(&sent), "{sent:?}");
    harness.detector.wait_held(3);
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(3));
    assert!(covered(&sent, 3, face_a()), "{sent:?}");
}

#[test]
fn nothing_is_held_after_a_cover_build_panic() {
    let (built, panicked) = mpsc::channel();
    let mut harness = Setup {
        detect: script(held_frames),
        limits: PATIENT,
        ..Setup::default()
    }
    .start_with_cover(move |render: RenderSettings| {
        if render.colour == OTHER_COLOUR {
            let _ = built.send(());
            panic!("scripted cover build panic");
        }
        real_cover(render)
    });
    hold_frame_one(&mut harness);
    harness.deliver(3, 20);
    let mut other = settings(FaceLostSetting::StrongBlur);
    other.render = render(OTHER_COLOUR);
    harness.pipeline().set_settings(other);
    harness.detector.release();
    panicked.recv_timeout(GUARD).unwrap();
    // Back to the settings frame 1 was sent under: only what the panic did
    // keeps frame 1 from being sent again.
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    harness.skip_sent();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

#[test]
fn nothing_is_held_after_a_dropped_send() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: PATIENT,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    harness.deliver(3, 20);
    let before = harness.status_now().not_sent;
    driver.set_room(false);
    harness.detector.release();
    harness.wait_status(|status| status.not_sent > before);
    driver.set_room(true);
    harness.skip_sent();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

#[test]
fn nothing_is_held_after_a_not_feeding_send() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: PATIENT,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    harness.deliver(3, 20);
    let before = harness.status_now().not_sent;
    driver.set_present(false);
    harness.detector.release();
    harness.wait_status(|status| status.not_sent > before);
    driver.set_present(true);
    harness.skip_sent();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

/// The driver goes while frame 2 is drawn: the transport was fed at the
/// pass's start, so the hand-off fails with an error.
#[test]
fn nothing_is_held_after_a_send_error() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            cover: script(|n| {
                if n == 2 {
                    CoverStep::Hold
                } else {
                    CoverStep::Draw
                }
            }),
            limits: PATIENT,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    harness.deliver(3, 20);
    harness.detector.release();
    harness.cover.wait_held(1);
    driver.set_present(false);
    harness.cover.release();
    harness.wait_status(|status| status.output == Some(ABSENT));
    driver.set_present(true);
    harness.skip_sent();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

#[test]
fn nothing_is_held_before_a_first_processed_frame() {
    let mut harness = Setup {
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start();
    for _ in 0..3 {
        let (sent, resent) = harness.next_resent();
        assert!(!resent && is_neutral(&sent), "{sent:?}");
    }
}

#[test]
fn nothing_is_held_across_a_stop_and_start() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: WATCHDOG,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    driver.set_present(false);
    harness.wait_status(|status| status.transport_start == Some(ABSENT));
    harness.skip_sent();
    driver.set_present(true);
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
    assert!(
        !harness.next_resent().1,
        "frame 1 was sent again on the new feed"
    );
}

#[test]
fn a_frozen_frame_is_not_held() {
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 2 => one(face_a()),
            5 => Step::Hold([None, None]),
            _ => NOTHING,
        }),
        settings: freeze(),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    harness.send(2, 33);
    harness.send(3, 66);
    assert_eq!(harness.send(4, 700).policy, FROZEN);
    harness.deliver(5, 733);
    harness.detector.wait_held(1);
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

#[test]
fn a_freeze_plan_drawn_solid_may_be_held() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 3 {
                Step::Hold([None, None])
            } else {
                NOTHING
            }
        }),
        settings: freeze(),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    let solid = harness.send(2, 600);
    let drawn = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
    assert_eq!(solid.policy, drawn);
    harness.deliver(3, 633);
    harness.detector.wait_held(1);
    let (sent, resent) = harness.next_resent();
    assert!(resent, "{sent:?}");
    assert_eq!(sent, solid);
}

#[test]
fn a_settings_change_ends_the_hold() {
    let (mut harness, _) = holding(WATCHDOG);
    let mut other = settings(FaceLostSetting::StrongBlur);
    other.render = render(OTHER_COLOUR);
    harness.pipeline().set_settings(other);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

#[test]
fn a_face_lost_change_alone_ends_the_hold() {
    let (mut harness, _) = holding(WATCHDOG);
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::ShowAsIs));
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

/// Frame 2 is planned under the starting settings and drawn under another
/// margin; the settings are then put back before the first refresh, so only
/// the rule that a pair drawn under other settings is not held keeps it
/// from being sent again.
#[test]
fn a_pair_drawn_under_another_setting_is_sent_but_not_held() {
    let mut harness = Setup {
        detect: script(|n| {
            if n == 3 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: PATIENT,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    let planned = settings(FaceLostSetting::StrongBlur);
    harness.deliver(1, 0);
    harness.cover.wait_held(1);
    harness.deliver(2, 10);
    harness.detector.wait_frame(2);
    harness.deliver(3, 20);
    harness.detector.wait_held(1);
    let mut drawn = planned;
    drawn.margin = garim_core::CoverMargin::Snug;
    harness.pipeline().set_settings(drawn);
    harness.cover.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    assert!(covered(&sent, 2, face_a()), "{sent:?}");
    harness.pipeline().set_settings(planned);
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

#[test]
fn a_pair_made_before_an_inference_panic_is_sent_but_not_held() {
    let (gates, make) = gated(
        &[0, 1],
        script(|n| if n == 3 { Step::Panic } else { one(face_a()) }),
    );
    let mut harness = Setup {
        cover: script(|n| {
            if n == 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: PATIENT,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start_with_detector(make);
    let _opens = Opens::of(gates.iter().cloned());
    harness.deliver(1, 0);
    harness.cover.wait_held(1);
    harness.deliver(2, 10);
    gates[2].wait_entered();
    gates[2].open();
    // Frame 3 reaches its gate only once pair 2 is in the mailbox.
    harness.deliver(3, 20);
    gates[3].wait_entered();
    gates[3].open();
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    harness.deliver(4, 30);
    gates[4].wait_entered();
    harness.cover.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    assert!(covered(&sent, 2, face_a()), "{sent:?}");
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
    open_all(&gates);
}

#[test]
fn an_inference_panic_ends_the_hold() {
    let (gates, make) = gated(
        &[0],
        script(|n| if n == 2 { Step::Panic } else { one(face_a()) }),
    );
    let mut harness = Setup {
        limits: WATCHDOG,
        ..Setup::default()
    }
    .start_with_detector(make);
    let _opens = Opens::of(gates.iter().cloned());
    harness.deliver(1, 0);
    gates[1].wait_entered();
    harness.deliver(2, 10);
    gates[1].open();
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    gates[2].wait_entered();
    assert!(harness.next_resent().1, "frame 1 was not held");
    harness.deliver(3, 20);
    gates[2].open();
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
    open_all(&gates);
}

#[test]
fn a_dead_inference_thread_ends_the_hold() {
    let panics = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        inference_clock_panics: Arc::clone(&panics),
        ..Setup::default()
    }
    .start();
    hold_frame_one(&mut harness);
    // Frame 2 is sent and held; the capture timeout after it (published
    // once frame 2 was sent, so it displaces nothing) reads the clock on
    // the inference thread, which ends that thread.
    panics.store(true, Ordering::SeqCst);
    harness.detector.release();
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    harness.fail(TIMEOUT);
    harness.wait_status(|status| status.inference == InferenceState::Stopped);
    harness.skip_sent();
    expect_hold_ended(&mut harness);
}

#[test]
fn a_hold_does_not_survive_a_wake() {
    for woken in [1001, 61_000] {
        let (mut harness, _) = holding(WATCHDOG);
        harness.set_clock(woken);
        harness.skip_sent();
        expect_hold_ended(&mut harness);
    }
}

/// A start that rests clears the transport's frame without asking for the
/// neutral frame after it; the fake records nothing while it rests, so the
/// order is read from the status. Every attempt raises `composed_frames`; a
/// resend the driver took also raises `sent`, a neutral frame not taken
/// raises `not_sent`, and a resend that found nothing raises neither. So
/// after the resends that went out, the attempts are exactly the limit's
/// neutral frames, one per limit: no resend that is not taken is attempted
/// after the one that found nothing. A taken one is ruled out there by the
/// transport, which has nothing to send again until a send is taken; from
/// the first neutral frame on, `sent` and `resent` not moving pins it too.
#[test]
fn a_resend_that_finds_nothing_sends_neutral_at_the_old_limit() {
    let (harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: WATCHDOG,
            ..Setup::default()
        },
    );
    let mut harness = harness;
    hold_frame_one(&mut harness);
    let before = harness.status_now();
    driver.set_resting(true);
    driver.set_present(false);
    let mut counts = Vec::new();
    for neutral in 1..=2 {
        let status = harness.wait_status(|status| status.not_sent == before.not_sent + neutral);
        let taken = status.sent - before.sent;
        assert_eq!(
            status.composed_frames - before.composed_frames,
            taken + neutral,
            "{before:?} {status:?}"
        );
        assert_eq!(status.composed, Some(PolicyOutput::Neutral));
        assert_eq!(status.timing.resent - before.timing.resent, taken);
        assert_eq!(status.published, Some(PolicyOutput::Covered));
        counts.push((status.sent, status.timing.resent));
    }
    assert_eq!(
        counts[0], counts[1],
        "a resend went out after the hold ended"
    );
}

#[test]
fn a_dropped_resend_ends_the_hold() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: WATCHDOG,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    let before = harness.status_now().not_sent;
    driver.set_room(false);
    harness.wait_status(|status| status.not_sent > before);
    driver.set_room(true);
    harness.skip_sent();
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

/// Counted from the status: every attempt counts in `composed_frames`, a
/// resend the driver took in `sent`, the limit's neutral frame it dropped
/// in `not_sent`, and a dropped resend in neither.
#[test]
fn a_dropped_resend_sends_neutral_one_limit_after_the_attempt() {
    let (mut harness, driver) = start_driven(
        true,
        Setup {
            detect: script(held_frames),
            limits: WATCHDOG,
            ..Setup::default()
        },
    );
    hold_frame_one(&mut harness);
    let before = harness.status_now();
    driver.set_room(false);
    let after = harness.wait_status(|status| status.not_sent == before.not_sent + 1);
    let attempts = after.composed_frames - before.composed_frames;
    let taken = after.sent - before.sent;
    assert_eq!(attempts - taken - 1, 1, "{before:?} {after:?}");
}

#[test]
fn a_resend_followed_at_once_by_the_real_pair_sends_the_pair() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    hold_frame_one(&mut harness);
    assert!(harness.next_resent().1);
    harness.detector.release();
    let sent = harness.next_composed();
    assert!(covered(&sent, 2, face_a()), "{sent:?}");
}

#[test]
fn a_resend_counts_in_sent_and_resent_and_keeps_what_was_published() {
    let (harness, _) = holding(WATCHDOG);
    let before = harness.wait_status(|status| status.timing.resent >= 1);
    let after = harness.wait_status(|status| status.timing.resent >= before.timing.resent + 2);
    assert_eq!(
        after.sent - before.sent,
        after.timing.resent - before.timing.resent
    );
    assert_eq!(
        after.composed_frames - before.composed_frames,
        after.sent - before.sent
    );
    assert_eq!(
        (after.published, after.fallback, after.composed),
        (
            Some(PolicyOutput::Covered),
            None,
            Some(PolicyOutput::Covered)
        )
    );
    assert_eq!(
        (after.neutral_sent, after.not_sent, after.output),
        (before.neutral_sent, before.not_sent, None)
    );
}

#[test]
fn a_resend_after_a_late_wake_counts_in_late_sends_and_the_first_resend_of_a_hold_does_not() {
    let (harness, _) = holding(WATCHDOG);
    let status = harness.wait_status(|status| status.timing.resent >= 2);
    assert_eq!(status.timing.late_sends, 0);
    // The next resend begins 290 ms of the loop's clock after the last
    // attempt; the resends after it do not.
    harness.set_clock(300);
    let status = harness.wait_status(|status| status.timing.late_sends >= 1);
    let status = harness.wait_status(|later| later.timing.resent >= status.timing.resent + 3);
    assert_eq!(status.timing.late_sends, 1);
}

#[test]
fn the_preview_shows_no_new_picture_while_holding() {
    let mut harness = Setup {
        detect: script(held_frames),
        limits: WATCHDOG,
        ..previewed()
    }
    .start();
    let first = hold_frame_one(&mut harness);
    let shown = preview_of(&mut harness, PolicyOutput::Covered);
    assert_eq!(shown.bytes, first.bytes);
    let resent = harness.status_now().timing.resent;
    harness.wait_status(|status| status.timing.resent >= resent + 3);
    assert!(
        harness.take_preview().is_none(),
        "a frame sent again was previewed"
    );
}

/// A frame shown as is that is sent again is reported as shown as is on
/// every resend: `Status::published` is what the keeper hands the window
/// and the tray as `published` (and keeps as its `last_published`) for the
/// bare-face warning, so it must not read as covered while a bare face
/// still goes out.
#[test]
fn a_resent_show_as_is_frame_is_still_reported_as_show_as_is() {
    let as_is = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
    let mut harness = Setup {
        detect: script(|n| {
            if n == 3 {
                Step::Hold([None, None])
            } else {
                NOTHING
            }
        }),
        settings: settings(FaceLostSetting::ShowAsIs),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    let shown = harness.send(2, 600);
    assert_eq!(shown.policy, as_is);
    harness.deliver(3, 633);
    harness.detector.wait_held(1);
    let before = harness.wait_status(|status| status.sent == 3);
    assert_eq!(before.published, Some(as_is));
    let after = harness.wait_status(|status| status.timing.resent >= before.timing.resent + 2);
    assert_eq!((after.published, after.fallback), (Some(as_is), None));
    for _ in 0..2 {
        let (sent, resent) = harness.next_resent();
        assert!(resent, "{sent:?}");
        assert_eq!(sent.policy, as_is);
        assert_eq!(sent.bytes, shown.bytes);
    }
}

// The face-landmark stage under the health-mask style's hold. The product
// turns it on under the Mask style (`UserSettings::pipeline`); these tests
// turn it on through `Settings.render` (`mask_hold_settings`), with the
// harness's own margin and colour. The scripted landmarker records
// every crop it is handed, so a test sees whether the follower started a
// face from its detection or followed it from its last points.

/// A harness under the mask hold.
fn mask_hold(setup: Setup) -> Harness {
    Setup {
        settings: mask_hold_settings(),
        ..setup
    }
    .start()
}

/// The time of frame `n` in the landmark tests: 100 ms apart from 100 ms.
fn time_of(n: u32) -> u64 {
    100 * u64::from(n)
}

/// The first frame whose face A has a landmark run: the tracker confirms
/// a track over 0.3 s of detections, and the cover policy lists only
/// confirmed tracks as landmark targets.
const FIRST_RUN: u32 = 4;

/// Sends the start-up frame and frames 1 to `last` with face A under a
/// paced harness; face A has runs from [`FIRST_RUN`]. Up to and including
/// the hold's first mask (the first frame whose plan draws face A `Mask`)
/// face A is covered, blurred when not ready, with no camera pixel, and no
/// frame is reported unmasked. After it (ADR-0004's amendment of
/// 2026-12-21) the plans are marked; the scripted gate's masks carry no
/// pose, so the cover cannot draw them: face A's region is sent as the
/// frame is, live, and the frame is reported unmasked.
fn followed_through(harness: &mut Harness, last: u32) {
    harness.next();
    let whole = (face_a().width * face_a().height) as usize;
    let mut first_mask = None;
    for n in 1..=last {
        let sent = harness.send(n, time_of(n));
        let unmasked = status_of_frame(harness, n).published_unmasked;
        if first_mask.is_none() {
            assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
            assert!(!unmasked, "frame {n}: reported unmasked before a mask");
            let draws = harness.cover.draws(n);
            if draws.contains(&RegionDraw::Mask(Slot::First)) {
                first_mask = Some(n);
            } else {
                assert_eq!(draws, [RegionDraw::Blur], "frame {n}: not a blur");
            }
            continue;
        }
        assert_eq!(sent.policy, PolicyOutput::Covered, "frame {n}: {sent:?}");
        assert_eq!(sent.fallback, None, "frame {n}");
        assert_eq!(frame_number(&sent.bytes), Some(n), "frame {n}: stood");
        assert_eq!(
            bare_pixels(&sent, n, face_a()),
            whole,
            "frame {n}: drawn over"
        );
        assert!(unmasked, "frame {n}: not reported unmasked");
    }
    assert_eq!(
        harness.landmarker.crops_of(last).len(),
        1,
        "no run on {last}"
    );
}

/// The one crop of frame `n`.
fn crop_of(harness: &Harness, n: u32) -> Crop {
    let crops = harness.landmarker.crops_of(n);
    assert_eq!(crops.len(), 1, "frame {n}: {crops:?}");
    crops[0]
}

/// Delivers frames with face A from `first` on, 100 ms apart from
/// `millis`, until one has a landmark run, and returns that run's crop.
fn first_crop_from(harness: &mut Harness, first: u32, millis: u64) -> Crop {
    for (k, n) in (first..first + 20).enumerate() {
        harness.send(n, millis + 100 * k as u64);
        if let Some(crop) = harness.landmarker.crops_of(n).first() {
            return *crop;
        }
    }
    panic!("no landmark run after frame {first}");
}

/// Delivers frame `n` and waits for its own pair to be sent, skipping
/// capture-timeout frames.
fn sent_frame(harness: &mut Harness, n: u32, millis: u64) -> Sent {
    harness.deliver(n, millis);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(n))
}

/// The next frame the policy planned neutral, skipping capture-timeout
/// frames.
fn next_policy_neutral(harness: &mut Harness) -> Sent {
    harness.next_matching(|sent| sent.fallback == Some(Fallback::NeutralPolicy))
}

#[test]
fn mask_hold_follows_cover_policy_when_landmarks_return_nothing() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|_| LandmarkStep::Absent),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=8 {
        let sent = harness.send(n, time_of(n));
        assert!(!is_neutral(&sent), "frame {n}");
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    assert_eq!(harness.landmarker.calls(), u64::from(8 - FIRST_RUN + 1));
}

#[test]
fn mask_hold_sends_neutral_frame_when_landmarks_error_or_time_out() {
    // Frame 4's run fails (`Retry`); frame 5's never returns. Frame 5 is
    // delivered while the detector holds frame 4, so no capture timeout
    // comes between them.
    let mut harness = mask_hold(Setup {
        detect: script(|n| {
            if n == FIRST_RUN {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        landmarks: script(|n| match n {
            FIRST_RUN => LandmarkStep::Fail(POSE_RETRY),
            5 => LandmarkStep::Hold,
            _ => LandmarkStep::Present,
        }),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    });
    for n in 1..FIRST_RUN {
        assert!(covered(
            &sent_frame(&mut harness, n, time_of(n)),
            n,
            face_a()
        ));
    }
    harness.skip_sent();
    harness.deliver(FIRST_RUN, time_of(FIRST_RUN));
    harness.detector.wait_held(1);
    harness.deliver(5, time_of(5));
    harness.detector.release();
    // The error: neutral at once, the frame's own pair.
    let sent = next_policy_neutral(&mut harness);
    assert!(is_neutral(&sent), "{sent:?}");
    // The hung run: no new plan; neutral at the output limit, as nothing
    // sent since the error may be sent again.
    harness.landmarker.wait_held(1);
    harness.skip_sent();
    for _ in 0..2 {
        let sent = harness.next();
        assert!(is_neutral(&sent), "{sent:?}");
        assert_eq!(frame_number(&sent.bytes), None);
    }
    // The run after the error starts again from the detection.
    assert!(crop_of(&harness, 5).is_detection_crop_of(face_a()));
}

#[test]
fn a_held_frame_behind_a_hung_landmark_run_ends_at_the_bound() {
    // The detector holds frame 3 until frame 4 waits in the capture's
    // mailbox, so no capture timeout comes between frame 3's send and
    // frame 4's hung run.
    let mut harness = mask_hold(Setup {
        detect: script(|n| {
            if n == 3 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        landmarks: script(|_| LandmarkStep::Hold),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    });
    for n in 1..=2 {
        sent_frame(&mut harness, n, time_of(n));
    }
    harness.deliver(3, time_of(3));
    harness.detector.wait_held(1);
    harness.deliver(FIRST_RUN, time_of(FIRST_RUN));
    harness.detector.release();
    let held = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(3));
    assert!(covered(&held, 3, face_a()), "{held:?}");
    harness.landmarker.wait_held(1);
    // Frame 3 is sent again until it is older than the bound by its
    // capture; never frame 4.
    let (again, resent) = harness.next_resent();
    assert!(resent, "{again:?}");
    assert_eq!(again.bytes, held.bytes);
    harness.set_clock(time_of(3) + 1001);
    harness.skip_sent();
    harness.next_matching(is_neutral);
    for _ in 0..2 {
        assert!(is_neutral(&harness.next()));
    }
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
}

#[test]
fn under_the_mask_hold_every_target_gets_one_landmark_run_each_frame() {
    let mut harness = mask_hold(Setup {
        detect: script(|_| Step::Faces([Some(face_a()), Some(face_b())])),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=7 {
        harness.send(n, time_of(n));
    }
    for n in FIRST_RUN..=7 {
        let crops = harness.landmarker.crops_of(n);
        assert_eq!(crops.len(), 2, "frame {n}: {crops:?}");
        assert_ne!(
            crops[0].centre, crops[1].centre,
            "frame {n}: one face run twice"
        );
    }
}

/// Faces A and B, and a third face on the left, in every frame.
struct ThreeFaces(Vec<Detection>);

impl Detect for ThreeFaces {
    fn detect(&mut self, _frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        Ok(&self.0)
    }
}

#[test]
fn under_the_mask_hold_a_third_face_gets_no_run_of_its_own() {
    let third = rect(16, 30, 12);
    let make = move || {
        Ok(ThreeFaces(
            [face_a(), face_b(), third].map(detection).to_vec(),
        ))
    };
    let mut harness = Setup {
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start_with_detector(make);
    harness.next();
    for n in 1..=7 {
        let sent = harness.send(n, time_of(n));
        assert_eq!(bare_pixels(&sent, n, third), 0, "frame {n}");
    }
    for n in FIRST_RUN..=7 {
        assert_eq!(harness.landmarker.crops_of(n).len(), 2, "frame {n}");
    }
}

#[test]
fn a_neutral_frame_under_the_mask_hold_runs_no_landmarks() {
    // Frame 5 holds more faces than the tracker takes: the tracker refuses
    // it, and the policy plans it, and the frames of one grace period
    // after it, neutral.
    let (seen, refused) = mpsc::channel();
    let make = move || {
        Ok(Crowd {
            crowded: 5,
            seen: seen.clone(),
            out: Vec::with_capacity(garim_core::CoverPolicy::MAX_FACES + 1),
        })
    };
    let mut harness = Setup {
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start_with_detector(make);
    harness.next();
    for n in 1..=4 {
        harness.send(n, time_of(n));
    }
    assert_eq!(harness.landmarker.crops_of(FIRST_RUN).len(), 1);
    for n in 5..=6 {
        let sent = harness.send(n, time_of(n));
        assert!(is_neutral(&sent), "frame {n}: {sent:?}");
        assert!(harness.landmarker.crops_of(n).is_empty(), "frame {n}");
    }
    refused.recv_timeout(GUARD).unwrap();
}

#[test]
fn the_landmarker_is_built_on_the_first_frame_under_the_style() {
    let mut harness = mask_hold(Setup::default());
    harness.next();
    harness.send(1, time_of(1));
    assert_eq!(harness.landmarker.builds(), 1);
    assert_eq!(harness.landmarker.calls(), 0, "a run before any target");
}

#[test]
fn the_switch_without_the_mask_style_and_the_style_without_the_switch_build_no_landmarker() {
    let mut switch_only = mask_hold_settings();
    switch_only.render.style = garim_core::CoverStyle::Mosaic;
    let mut style_only = mask_hold_settings();
    style_only.render.mask_hold = false;
    for settings in [switch_only, style_only] {
        let mut harness = Setup {
            settings,
            ..Setup::default()
        }
        .start();
        harness.next();
        for n in 1..=6 {
            assert!(covered(&harness.send(n, time_of(n)), n, face_a()));
        }
        assert_eq!(harness.landmarker.builds(), 0, "{settings:?}");
        assert_eq!(harness.gate.total(), 0, "{settings:?}");
    }
}

#[test]
fn a_frame_of_another_size_or_without_a_detector_builds_no_landmarker() {
    let small = FrameSize::new(64, 36).unwrap();
    let mut other_size = mask_hold(Setup {
        capture_size: small,
        ..Setup::default()
    });
    other_size.next();
    other_size.deliver_from(1, 0, small);
    assert!(is_neutral(&other_size.next()));
    assert_eq!(other_size.landmarker.builds(), 0);

    let mut no_detector = mask_hold(Setup {
        detector_builds: script(|_| Some(DETECT_RESTART)),
        ..Setup::default()
    });
    no_detector.next();
    assert!(is_neutral(&no_detector.send(1, 0)));
    assert_eq!(no_detector.landmarker.builds(), 0);
}

#[test]
fn the_frame_on_which_the_landmarker_build_fails_is_neutral() {
    let mut harness = mask_hold(Setup {
        landmarker_builds: script(|_| Some(POSE_RESTART)),
        ..Setup::default()
    });
    harness.next();
    let sent = harness.send(1, time_of(1));
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(harness.landmarker.builds(), 1);
    // The build runs before the detector, and the frame goes no further.
    assert_eq!(harness.detector.calls(), 0);
    // The pair is handed over before the state is written, so `sent` can be seen first.
    let status = harness
        .wait_status(|status| status.sent == 2 && status.inference == InferenceState::Running);
    assert_eq!(status.inference, InferenceState::Running);
}

/// The detector's faces in the frames of the unavailable-landmarker test:
/// face A alone to frame 5 (with the hold frame 1 never reaches the
/// detector, so the tracker confirms A on frame 5, 0.3 s after frame 2),
/// both faces on frames 6 to 9, nobody on 10 and 11, then face A on every
/// other frame.
fn unavailable_faces(n: u32) -> Step {
    match n {
        ..=5 => one(face_a()),
        6..=9 => Step::Faces([Some(face_a()), Some(face_b())]),
        10..=11 => NOTHING,
        _ if n.is_multiple_of(2) => one(face_a()),
        _ => NOTHING,
    }
}

/// The policy's output for frames 1 to `last` of `faces` without the hold.
fn policies_without_the_hold(faces: fn(u32) -> Step, last: u32) -> Vec<PolicyOutput> {
    let mut harness = Setup {
        detect: script(faces),
        ..Setup::default()
    }
    .start();
    harness.next();
    let sent = (1..=last).map(|n| harness.send(n, time_of(n)));
    sent.map(|sent| sent.policy).collect()
}

/// The faces of `faces`' frame `n`: none for a frame with no face.
fn faces_of(faces: fn(u32) -> Step, n: u32) -> [Option<garim_core::PixelRect>; 2] {
    match faces(n) {
        Step::Faces(faces) => faces,
        step => panic!("frame {n}: {step:?}"),
    }
}

/// `unavailable_faces` as the detector sees them with the hold: frame 1
/// fails before the detector, so it brings no face.
fn unavailable_faces_after_the_failing_frame(n: u32) -> Step {
    if n == 1 {
        NOTHING
    } else {
        unavailable_faces(n)
    }
}

/// B is first seen on frame 6, after the frame on which the tracker
/// confirms A, so it does not count (ADR-0004's second amendment of
/// 2026-12-20) until the tracker confirms B's own track: wholly bare until
/// then, blurred from then on, and held after it leaves. A is covered
/// throughout. The run without the hold is given the same faces, frame 1
/// empty, so that its tracker confirms A on the same frame.
#[test]
fn an_unavailable_landmarker_blurs_every_covered_face_and_is_neutral_only_on_the_failing_frame() {
    const LAST: u32 = 17;
    let frames: Vec<_> = (1..=LAST)
        .map(|n| (time_of(n), faces_of(unavailable_faces, n)))
        .collect();
    let not_counting = frames_of_b_not_counting_in(&frames);
    assert_eq!(not_counting, 6..9, "B bare on 6 to 8, blurred from 9");
    let without = policies_without_the_hold(unavailable_faces_after_the_failing_frame, LAST);
    let mut harness = mask_hold(Setup {
        detect: script(unavailable_faces),
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=LAST {
        let sent = harness.send(n, time_of(n));
        let status = harness.wait_status(|status| {
            status.sent == u64::from(n) + 1 && status.inference == InferenceState::Running
        });
        assert_eq!(status.inference, InferenceState::Running, "frame {n}");
        if n == 1 {
            assert!(is_neutral(&sent), "the failing frame: {sent:?}");
            continue;
        }
        // Never neutral, also when the face drops out every other frame.
        assert!(!is_neutral(&sent), "frame {n}: {sent:?}");
        // As without the hold: faces covered, a lost face held.
        assert_eq!(sent.policy, without[n as usize - 1], "frame {n}");
        assert_eq!(frame_number(&sent.bytes), Some(n));
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "frame {n}");
        let b = bare_pixels(&sent, n, face_b());
        if not_counting.contains(&n) {
            assert_eq!(b, pixel_count(face_b()), "B wholly bare on frame {n}");
        } else if n >= not_counting.end && n <= 11 {
            assert_eq!(b, 0, "B blurred or held on frame {n}");
        }
    }
    assert_eq!(harness.landmarker.builds(), 1);
    assert_eq!(harness.landmarker.calls(), 0);
}

/// The script of the unavailable-landmarker test as it was before B was
/// moved: A alone to frame 4, both faces on frames 5 and 6, nobody on 7
/// and 8, then A on every other frame.
fn b_on_the_confirming_frame(n: u32) -> Step {
    match n {
        ..=4 => one(face_a()),
        5..=6 => Step::Faces([Some(face_a()), Some(face_b())]),
        7..=8 => NOTHING,
        _ if n.is_multiple_of(2) => one(face_a()),
        _ => NOTHING,
    }
}

/// `b_on_the_confirming_frame` as the detector sees it with the hold.
fn b_on_the_confirming_frame_after_the_failing_frame(n: u32) -> Step {
    if n == 1 {
        NOTHING
    } else {
        b_on_the_confirming_frame(n)
    }
}

/// Frame 1 fails before the detector, so the tracker confirms A only on
/// frame 5, the frame B arrives: B is made in the frame that closes the
/// exemption and counts (ADR-0004's second amendment of 2026-12-20), so
/// every face is covered and B is held after it leaves. The run without
/// the hold is given the same faces, frame 1 empty.
#[test]
fn an_unavailable_landmarker_blurs_a_face_made_on_the_confirming_frame() {
    const LAST: u32 = 14;
    let without =
        policies_without_the_hold(b_on_the_confirming_frame_after_the_failing_frame, LAST);
    let mut harness = mask_hold(Setup {
        detect: script(b_on_the_confirming_frame),
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=LAST {
        let sent = harness.send(n, time_of(n));
        harness.wait_status(|status| {
            status.sent == u64::from(n) + 1 && status.inference == InferenceState::Running
        });
        if n == 1 {
            assert!(is_neutral(&sent), "the failing frame: {sent:?}");
            continue;
        }
        assert_eq!(sent.policy, without[n as usize - 1], "frame {n}");
        for face in faces_of(b_on_the_confirming_frame, n).into_iter().flatten() {
            assert_eq!(bare_pixels(&sent, n, face), 0, "frame {n}");
        }
        if (7..=8).contains(&n) {
            assert_eq!(bare_pixels(&sent, n, face_b()), 0, "B held on frame {n}");
        }
    }
    assert_eq!(harness.landmarker.calls(), 0);
}

#[test]
fn a_fatal_landmark_build_is_not_retried_while_the_style_stays_on() {
    let mut harness = mask_hold(Setup {
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        ..Setup::default()
    });
    harness.next();
    assert!(is_neutral(&harness.send(1, 100)));
    for (n, millis) in [(2, 200), (3, 31_000), (4, 62_000)] {
        let sent = harness.send(n, millis);
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    assert_eq!(harness.landmarker.builds(), 1);
    let status = harness.wait_status(|status| status.sent == 5);
    assert_eq!(status.inference, InferenceState::Running);
}

/// A build that fails with `Restart` ends the stage as `Fatal` does
/// (ADR-0004's amendment: a build that returns an error ends the stage at
/// once): no build follows, also more than a capture timeout (30 s) of
/// capture time later, and every frame after the failing one is blurred.
#[test]
fn a_build_that_returns_any_error_ends_the_stage_at_once() {
    let mut harness = mask_hold(Setup {
        landmarker_builds: script(|_| Some(POSE_RESTART)),
        ..Setup::default()
    });
    harness.next();
    assert!(is_neutral(&harness.send(1, time_of(1))));
    blurred_without_runs(&mut harness, 2..=2, time_of(2));
    blurred_without_runs(&mut harness, 3..=4, time_of(1) + 30_100);
    blurred_without_runs(&mut harness, 5..=5, time_of(1) + 62_000);
    assert_eq!(harness.landmarker.builds(), 1);
}

#[test]
fn a_panic_does_not_retry_a_fatal_landmark_build() {
    let mut harness = mask_hold(Setup {
        detect: script(|n| if n == 2 { Step::Panic } else { one(face_a()) }),
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    });
    harness.deliver(1, time_of(1));
    harness.next_matching(|sent| sent.fallback == Some(Fallback::NeutralPolicy));
    harness.deliver(2, time_of(2));
    harness.detector.wait_frame(2);
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    harness.deliver(3, time_of(3));
    harness.detector.wait_frame(3);
    harness.wait_status(|status| status.inference == InferenceState::Running);
    assert_eq!(harness.detector.builds(), 2, "the panic did not restart");
    assert_eq!(harness.landmarker.builds(), 1);
}

/// Delivers frame `n` at `millis` and returns its sent frame with whether
/// it had a landmark run.
fn send_counting_runs(harness: &mut Harness, n: u32, millis: u64) -> (Sent, bool) {
    let calls = harness.landmarker.calls();
    let sent = harness.send(n, millis);
    (sent, harness.landmarker.calls() > calls)
}

/// Delivers frames from `first` on, 100 ms apart from `millis`, until one
/// has a landmark run; every frame before it is covered (blurred), and the
/// frame with the run is returned with its number.
fn until_a_run(harness: &mut Harness, first: u32, millis: u64) -> (u32, Sent) {
    for (k, n) in (first..first + 20).enumerate() {
        let (sent, ran) = send_counting_runs(harness, n, millis + 100 * k as u64);
        if ran {
            return (n, sent);
        }
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    panic!("no landmark run after frame {first}");
}

/// Sends frames `range`, 100 ms apart from `millis`: each covered, none
/// with a landmark run.
fn blurred_without_runs(harness: &mut Harness, range: std::ops::RangeInclusive<u32>, millis: u64) {
    let first = *range.start();
    for n in range {
        let (sent, ran) = send_counting_runs(harness, n, millis + 100 * u64::from(n - first));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        assert!(!ran, "frame {n} ran landmarks");
    }
}

#[test]
fn a_landmarker_that_fails_after_every_rebuild_is_given_up_after_three_restarts() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|_| LandmarkStep::Fail(POSE_RESTART)),
        ..Setup::default()
    });
    followed_through_failing(&mut harness);
    // The back-off: blurred, no build, until a capture timeout (30 s) of
    // capture time after each restart, whose rebuilt landmarker fails on
    // its first run again.
    let mut n = FIRST_RUN + 1;
    let mut millis = time_of(FIRST_RUN);
    for builds in 2..=3 {
        blurred_without_runs(&mut harness, n..=n + 1, millis + 100);
        assert_eq!(harness.landmarker.builds(), builds - 1);
        millis += 30_000;
        let (ran, sent) = until_a_run(&mut harness, n + 2, millis);
        assert!(is_neutral(&sent), "frame {ran}: {sent:?}");
        assert_eq!(harness.landmarker.builds(), builds);
        (n, millis) = (ran + 1, millis + 100 * u64::from(ran - n - 2));
    }
    // Closed on the third: blurred from then on, also 60 s later.
    blurred_without_runs(&mut harness, n..=n + 1, millis + 100);
    blurred_without_runs(&mut harness, n + 2..=n + 3, millis + 60_000);
    assert_eq!(harness.landmarker.builds(), 3);
    assert_eq!(harness.landmarker.calls(), 3);
    let status = harness.wait_status(|status| status.sent == u64::from(n) + 4);
    assert_eq!(status.inference, InferenceState::Running);
}

#[test]
fn an_unavailable_landmarker_is_neutral_on_a_tracker_error_too() {
    // Frame 2 holds more faces than the tracker takes; the landmarker's
    // build failed for good on frame 1.
    let (seen, refused) = mpsc::channel();
    let make = move || {
        Ok(Crowd {
            crowded: 2,
            seen: seen.clone(),
            out: Vec::with_capacity(garim_core::CoverPolicy::MAX_FACES + 1),
        })
    };
    let mut harness = Setup {
        settings: mask_hold_settings(),
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        ..Setup::default()
    }
    .start_with_detector(make);
    harness.next();
    assert!(is_neutral(&harness.send(1, time_of(1))));
    let sent = harness.send(2, time_of(2));
    refused.recv_timeout(GUARD).unwrap();
    assert!(is_neutral(&sent), "{sent:?}");
    let status = harness.wait_status(|status| status.sent == 3);
    assert_eq!(status.inference, InferenceState::Running);
}

/// Frames 1 to 3 covered, then frame 4's run, which fails: neutral.
fn followed_through_failing(harness: &mut Harness) {
    harness.next();
    for n in 1..FIRST_RUN {
        assert!(covered(&harness.send(n, time_of(n)), n, face_a()));
    }
    assert!(is_neutral(&harness.send(FIRST_RUN, time_of(FIRST_RUN))));
    assert_eq!(harness.landmarker.calls(), 1);
}

/// Landmark runs that fail with `Retry` on frames 4 to 6, the rest present.
fn retry_on_frames_4_to_6(n: u32) -> LandmarkStep {
    match n {
        4..=6 => LandmarkStep::Fail(POSE_RETRY),
        _ => LandmarkStep::Present,
    }
}

/// Frames 1 to 3 covered, frames 4 to 6 neutral (each a run that fails),
/// frame 7 blurred with no run: the stage closed on frame 6.
fn closed_on_frame_6(harness: &mut Harness) {
    harness.next();
    for n in 1..FIRST_RUN {
        assert!(covered(&harness.send(n, time_of(n)), n, face_a()));
    }
    for n in FIRST_RUN..=6 {
        let (sent, ran) = send_counting_runs(harness, n, time_of(n));
        assert!(is_neutral(&sent) && ran, "frame {n}: {sent:?}");
    }
    blurred_without_runs(harness, 7..=7, time_of(7));
}

#[test]
fn a_landmarker_that_fails_with_retry_on_every_run_is_given_up_after_three_failures() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|_| LandmarkStep::Fail(POSE_RETRY)),
        ..Setup::default()
    });
    closed_on_frame_6(&mut harness);
    blurred_without_runs(&mut harness, 8..=10, time_of(8));
    assert_eq!(harness.landmarker.calls(), 3);
    assert_eq!(harness.landmarker.builds(), 1);
}

#[test]
fn a_landmark_run_that_panics_every_time_is_given_up_after_three_panics() {
    // Each panic rebuilds the tracker, so face A needs its confirmation
    // frames again: its runs come on frames 4, 8 and 12. A panicked frame
    // hands nothing over; the paced output sends nothing in its place.
    let mut harness = mask_hold(Setup {
        landmarks: script(|_| LandmarkStep::PanicInRun),
        ..Setup::default()
    });
    harness.next();
    for panicked in [FIRST_RUN, 2 * FIRST_RUN, 3 * FIRST_RUN] {
        for n in panicked + 1 - FIRST_RUN..panicked {
            let sent = harness.send(n, time_of(n));
            assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        }
        harness.deliver(panicked, time_of(panicked));
        harness.landmarker.wait_frame(panicked);
        harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    }
    blurred_without_runs(&mut harness, 13..=16, time_of(13));
    assert_eq!(harness.landmarker.builds(), 3);
    assert_eq!(harness.landmarker.calls(), 3);
    assert_eq!(
        harness.detector.builds(),
        4,
        "the detector is rebuilt after each panic"
    );
}

/// The landmark steps of the stable-stretch test: present, except `Retry`
/// on frames 4 and 5 and on every frame from 50 on.
fn retry_before_and_after_a_stable_stretch(n: u32) -> LandmarkStep {
    match n {
        4 | 5 | 50.. => LandmarkStep::Fail(POSE_RETRY),
        _ => LandmarkStep::Present,
    }
}

#[test]
fn a_failure_after_thirty_seconds_and_ten_good_frames_starts_the_count_again() {
    let mut harness = mask_hold(Setup {
        landmarks: script(retry_before_and_after_a_stable_stretch),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=16 {
        let sent = harness.send(n, time_of(n));
        assert_eq!(is_neutral(&sent), n == 4 || n == 5, "frame {n}: {sent:?}");
    }
    // Two counted failures (4 and 5), then eleven good frames; frame 50's
    // run, more than 30 s after frame 5, fails: forgiven, the count is 0.
    let (forgiven, sent) = until_a_run(&mut harness, 50, time_of(5) + 30_000);
    assert!(is_neutral(&sent), "frame {forgiven}: {sent:?}");
    let millis = time_of(5) + 30_000 + 100 * u64::from(forgiven - 50);
    // Two more quick failures do not close; the third does.
    for k in 1..=3 {
        let n = forgiven + k;
        let (sent, ran) = send_counting_runs(&mut harness, n, millis + 100 * u64::from(k));
        assert!(is_neutral(&sent) && ran, "frame {n}: {sent:?}");
    }
    let next = forgiven + 4;
    blurred_without_runs(&mut harness, next..=next + 1, millis + 400);
    assert_eq!(harness.landmarker.builds(), 1);
}

/// Face A on every frame below 20 and from 40 on; nobody on frames 20 to
/// 39.
fn idle_from_20_to_39(n: u32) -> Step {
    if (20..40).contains(&n) {
        NOTHING
    } else {
        one(face_a())
    }
}

#[test]
fn a_restart_on_the_first_run_of_an_old_idle_landmarker_counts() {
    let mut harness = mask_hold(Setup {
        detect: script(idle_from_20_to_39),
        landmarks: script(|_| LandmarkStep::Fail(POSE_RESTART)),
        ..Setup::default()
    });
    followed_through_failing(&mut harness);
    // The second quick restart, on the first run of the landmarker built
    // after the back-off.
    let (ran, sent) = until_a_run(&mut harness, FIRST_RUN + 1, time_of(FIRST_RUN) + 30_000);
    assert!(is_neutral(&sent), "frame {ran}: {sent:?}");
    let restarted = time_of(FIRST_RUN) + 30_000 + 100 * u64::from(ran - FIRST_RUN - 1);
    // A rebuild on a faceless frame after the back-off, then twelve
    // faceless frames over 31 s: an old landmarker that has given no
    // landmarks. More than ten, so a rule that took a frame with no target
    // as a good frame would forgive the failure below.
    let rebuilt = restarted + 30_000;
    for (k, n) in (20..=31).enumerate() {
        harness.send(n, rebuilt + 2_800 * k as u64);
    }
    assert_eq!(harness.landmarker.builds(), 3);
    // Face A appears; its first run fails: the third counted failure.
    let (closing, sent) = until_a_run(&mut harness, 40, rebuilt + 31_100);
    assert!(is_neutral(&sent), "frame {closing}: {sent:?}");
    let after = rebuilt + 31_100 + 100 * u64::from(closing - 40);
    blurred_without_runs(&mut harness, closing + 1..=closing + 2, after + 100);
    blurred_without_runs(&mut harness, closing + 3..=closing + 3, after + 31_000);
    assert_eq!(harness.landmarker.builds(), 3);
}

/// Not present below frame 50, `Retry` from 50 on.
fn absent_then_retry_from_frame_50(n: u32) -> LandmarkStep {
    if n >= 50 {
        LandmarkStep::Fail(POSE_RETRY)
    } else {
        LandmarkStep::Absent
    }
}

#[test]
fn a_stretch_of_not_present_answers_is_not_stable() {
    let mut harness = mask_hold(Setup {
        landmarks: script(absent_then_retry_from_frame_50),
        ..Setup::default()
    });
    // Built on frame 1; twelve runs (frames 4 to 15) whose face is not
    // present.
    harness.next();
    for n in 1..=15 {
        let (sent, ran) = send_counting_runs(&mut harness, n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        assert_eq!(ran, n >= FIRST_RUN, "frame {n}");
    }
    // 32 s after the build, three quick failures: none is forgiven, as no
    // frame gave landmarks; the third closes.
    let (first, sent) = until_a_run(&mut harness, 50, 32_000);
    assert!(is_neutral(&sent), "frame {first}: {sent:?}");
    let millis = 32_000 + 100 * u64::from(first - 50);
    for k in 1..=2 {
        let n = first + k;
        let (sent, ran) = send_counting_runs(&mut harness, n, millis + 100 * u64::from(k));
        assert!(is_neutral(&sent) && ran, "frame {n}: {sent:?}");
    }
    blurred_without_runs(&mut harness, first + 3..=first + 5, millis + 300);
    assert_eq!(harness.landmarker.builds(), 1);
}

#[test]
fn a_fatal_landmark_run_is_neutral_then_blurred_and_not_rebuilt_while_the_style_stays_on() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| {
            if n == FIRST_RUN {
                LandmarkStep::Fail(POSE_FATAL)
            } else {
                LandmarkStep::Present
            }
        }),
        ..Setup::default()
    });
    followed_through_failing(&mut harness);
    let status = harness.wait_status(|status| status.sent == u64::from(FIRST_RUN) + 1);
    assert_eq!(status.inference, InferenceState::Running);
    blurred_without_runs(&mut harness, 5..=6, time_of(5));
    blurred_without_runs(&mut harness, 7..=7, time_of(7) + 60_000);
    assert_eq!(harness.landmarker.builds(), 1);
    // Off the style and on again: built afresh.
    let sent = off_and_on_again_at(&mut harness, 8, time_of(8) + 60_000);
    assert!(!is_neutral(&sent), "frame 9: {sent:?}");
}

/// The landmark steps of the new-stretch test: present below frame 50,
/// `Retry` from 50 on.
fn retry_from_frame_50(n: u32) -> LandmarkStep {
    if n >= 50 {
        LandmarkStep::Fail(POSE_RETRY)
    } else {
        LandmarkStep::Present
    }
}

/// Face A below 60 and from 70 on; nobody on frames 60 to 69.
fn idle_from_60_to_69(n: u32) -> Step {
    if (60..70).contains(&n) {
        NOTHING
    } else {
        one(face_a())
    }
}

#[test]
fn a_retry_starts_a_new_stretch_of_time_and_good_frames() {
    let mut harness = mask_hold(Setup {
        detect: script(idle_from_60_to_69),
        landmarks: script(retry_from_frame_50),
        ..Setup::default()
    });
    // Built on frame 1 (100 ms); ten good frames, 4 to 13.
    followed_through(&mut harness, 13);
    // A `Retry` before 30 s since the build: counted, and a new stretch.
    let (first, sent) = until_a_run(&mut harness, 50, 29_000);
    assert!(is_neutral(&sent), "frame {first}: {sent:?}");
    let failed = 29_000 + 100 * u64::from(first - 50);
    assert!(
        failed < time_of(1) + 30_000,
        "the first failure at {failed} ms"
    );
    // Faceless frames to 61 s.
    for (k, n) in (60..=62).enumerate() {
        harness.send(n, 40_000 + 10_000 * k as u64);
    }
    // The first face's run, 32 s after the failure but with no good frame
    // since: counted; one more closes.
    let (second, sent) = until_a_run(&mut harness, 70, failed + 32_000);
    assert!(is_neutral(&sent), "frame {second}: {sent:?}");
    let millis = failed + 32_000 + 100 * u64::from(second - 70);
    let (sent, ran) = send_counting_runs(&mut harness, second + 1, millis + 100);
    assert!(is_neutral(&sent) && ran, "frame {}: {sent:?}", second + 1);
    blurred_without_runs(&mut harness, second + 2..=second + 3, millis + 200);
    assert_eq!(harness.landmarker.builds(), 1);
}

/// Landmark runs that fail with `Retry` on frames 4 and 5; a detector
/// that panics on frame 6.
fn primed_then_a_detector_panic() -> Harness {
    let mut harness = mask_hold(Setup {
        detect: script(|n| if n == 6 { Step::Panic } else { one(face_a()) }),
        landmarks: script(|n| {
            if n == 4 || n == 5 {
                LandmarkStep::Fail(POSE_RETRY)
            } else {
                LandmarkStep::Present
            }
        }),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=5 {
        assert_eq!(is_neutral(&harness.send(n, time_of(n))), n >= FIRST_RUN);
    }
    harness.deliver(6, time_of(6));
    harness.detector.wait_frame(6);
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    harness
}

#[test]
fn a_panic_outside_the_landmark_run_is_not_counted() {
    // Two counted failures within 30 s: a count that also took the panic
    // would have closed the stage.
    let mut harness = primed_then_a_detector_panic();
    let (ran, sent) = until_a_run(&mut harness, 7, time_of(7));
    assert!(covered(&sent, ran, face_a()), "frame {ran}: {sent:?}");
    let (sent, ran_again) = send_counting_runs(&mut harness, ran + 1, time_of(ran + 1));
    assert!(covered(&sent, ran + 1, face_a()) && ran_again, "{sent:?}");
    assert_eq!(harness.landmarker.builds(), 2);
}

#[test]
fn a_panic_after_giving_up_does_not_rebuild_the_landmarker() {
    let mut harness = mask_hold(Setup {
        detect: script(|n| if n == 8 { Step::Panic } else { one(face_a()) }),
        landmarks: script(retry_on_frames_4_to_6),
        ..Setup::default()
    });
    closed_on_frame_6(&mut harness);
    harness.deliver(8, time_of(8));
    harness.detector.wait_frame(8);
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    blurred_without_runs(&mut harness, 9..=14, time_of(9));
    assert_eq!(harness.landmarker.builds(), 1);
    assert_eq!(harness.detector.builds(), 2, "the panic did not restart");
}

/// Sends frame `n` off the style, then frame `n + 1` back under it, which
/// builds the landmarker once more.
fn off_and_on_again(harness: &mut Harness, n: u32) -> Sent {
    off_and_on_again_at(harness, n, time_of(n))
}

/// [`off_and_on_again`] with frame `n` at `millis` and frame `n + 1` 100 ms
/// later.
fn off_and_on_again_at(harness: &mut Harness, n: u32, millis: u64) -> Sent {
    let builds = harness.landmarker.builds();
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    assert!(covered(&harness.send(n, millis), n, face_a()));
    harness.pipeline().set_settings(mask_hold_settings());
    let sent = harness.send(n + 1, millis + 100);
    assert_eq!(harness.landmarker.builds(), builds + 1, "frame {}", n + 1);
    sent
}

#[test]
fn switching_the_style_off_and_on_tries_the_landmarker_again() {
    // After a fatal load.
    let mut fatal = mask_hold(Setup {
        landmarker_builds: script(|k| (k == 0).then_some(POSE_FATAL)),
        ..Setup::default()
    });
    fatal.next();
    assert!(is_neutral(&fatal.send(1, time_of(1))));
    blurred_without_runs(&mut fatal, 2..=2, time_of(2));
    off_and_on_again(&mut fatal, 3);

    // After a closing; the count starts from 0: two quick failures (frames
    // 9 and 10) do not close, so frame 11 runs.
    let mut closed = mask_hold(Setup {
        landmarks: script(|n| match n {
            4..=6 | 9 | 10 => LandmarkStep::Fail(POSE_RETRY),
            _ => LandmarkStep::Present,
        }),
        ..Setup::default()
    });
    closed_on_frame_6(&mut closed);
    let sent = off_and_on_again(&mut closed, 8);
    assert!(is_neutral(&sent), "frame 9: {sent:?}");
    let (sent, ran) = send_counting_runs(&mut closed, 10, time_of(10));
    assert!(is_neutral(&sent) && ran, "frame 10: {sent:?}");
    let (sent, ran) = send_counting_runs(&mut closed, 11, time_of(11));
    assert!(covered(&sent, 11, face_a()) && ran, "frame 11: {sent:?}");

    // During a `Restart`'s back-off (30 s of capture time).
    let mut backing_off = mask_hold(Setup {
        landmarks: script(|n| {
            if n == FIRST_RUN {
                LandmarkStep::Fail(POSE_RESTART)
            } else {
                LandmarkStep::Present
            }
        }),
        ..Setup::default()
    });
    followed_through_failing(&mut backing_off);
    blurred_without_runs(&mut backing_off, 5..=5, time_of(5));
    let sent = off_and_on_again(&mut backing_off, 6);
    assert!(covered(&sent, 7, face_a()), "frame 7: {sent:?}");
}

// The order of plans: no blurred frame is planned with a hold left from
// before the failure. Every way into the blurred frames of an unavailable
// landmarker passes a neutral plan first, and the first frame back under
// the style after a closing builds.

#[test]
fn the_frame_of_a_run_error_is_neutral_before_any_blurred_frame() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|_| LandmarkStep::Fail(POSE_RESTART)),
        ..Setup::default()
    });
    followed_through_failing(&mut harness);
    blurred_without_runs(&mut harness, 5..=6, time_of(5));
}

#[test]
fn the_closing_frame_is_neutral_before_any_blurred_frame() {
    let mut harness = mask_hold(Setup {
        landmarks: script(retry_on_frames_4_to_6),
        ..Setup::default()
    });
    closed_on_frame_6(&mut harness);
}

#[test]
fn a_closing_panic_in_the_run_hands_nothing_before_any_blurred_frame() {
    // Two counted `Retry`s, then a run that panics: the third, closing.
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| match n {
            4 | 5 => LandmarkStep::Fail(POSE_RETRY),
            _ => LandmarkStep::PanicInRun,
        }),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=5 {
        assert_eq!(is_neutral(&harness.send(n, time_of(n))), n >= FIRST_RUN);
    }
    harness.deliver(6, time_of(6));
    harness.landmarker.wait_frame(6);
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    // Nothing was sent for frame 6: the next frame sent is frame 7's.
    blurred_without_runs(&mut harness, 7..=8, time_of(7));
    assert_eq!(harness.landmarker.builds(), 1);
}

#[test]
fn the_first_frame_back_under_the_style_after_a_closing_builds() {
    // Its build fails: neutral.
    let mut failing = mask_hold(Setup {
        landmarks: script(retry_on_frames_4_to_6),
        landmarker_builds: script(|k| (k == 1).then_some(POSE_RESTART)),
        ..Setup::default()
    });
    closed_on_frame_6(&mut failing);
    let sent = off_and_on_again(&mut failing, 8);
    assert!(is_neutral(&sent), "frame 9: {sent:?}");
    // It builds: planned with its own answers, a run on the frame itself.
    let mut building = mask_hold(Setup {
        landmarks: script(retry_on_frames_4_to_6),
        ..Setup::default()
    });
    closed_on_frame_6(&mut building);
    let calls = building.landmarker.calls();
    let sent = off_and_on_again(&mut building, 8);
    assert!(covered(&sent, 9, face_a()), "frame 9: {sent:?}");
    assert_eq!(building.landmarker.calls(), calls + 1, "no run on frame 9");
}

// The preview picture's mask hint: whether a face was drawn as a blur under
// the hold, and whether the landmark stage was closed for that frame. Each
// test takes the picture after every send, so the hint read is that of the
// frame just sent (`take_preview` returns the newest since the last call).

/// Takes the start-up neutral frame and its picture, which says no blur.
fn hinted_start(harness: &mut Harness) {
    assert!(is_neutral(&harness.next()));
    assert_eq!(taken_hint(harness), MaskHint::NoBlur, "the start-up frame");
}

/// The mask hint of the newest preview picture.
fn taken_hint(harness: &mut Harness) -> MaskHint {
    harness
        .take_preview()
        .expect("no preview picture")
        .mask_hint()
}

/// Sends frame `n` at `millis`; its sent frame and its picture's hint.
fn send_hinted(harness: &mut Harness, n: u32, millis: u64) -> (Sent, MaskHint) {
    let sent = harness.send(n, millis);
    (sent, taken_hint(harness))
}

/// Sends frames `range` at their [`time_of`]: each covered, each picture
/// with `hint`.
fn hinted_covered(harness: &mut Harness, range: std::ops::RangeInclusive<u32>, hint: MaskHint) {
    for n in range {
        let (sent, shown) = send_hinted(harness, n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        assert_eq!(shown, hint, "frame {n}");
    }
}

/// Sends frame `n` at `millis` and asserts it went out neutral with a
/// picture that says no blur.
fn hinted_neutral(harness: &mut Harness, n: u32, millis: u64) {
    let (sent, hint) = send_hinted(harness, n, millis);
    assert!(is_neutral(&sent), "frame {n}: {sent:?}");
    assert_eq!(hint, MaskHint::NoBlur, "frame {n}");
}

/// Face A on frames 1 to 4, nobody from 5 on.
fn face_then_nobody(n: u32) -> Step {
    if n <= 4 { one(face_a()) } else { NOTHING }
}

#[test]
fn after_a_failed_landmark_build_the_picture_says_masks_are_unavailable() {
    for error in [POSE_RESTART, POSE_FATAL] {
        let mut harness = mask_hold(Setup {
            detect: script(face_then_nobody),
            landmarker_builds: script(move |_| Some(error)),
            ..previewed()
        });
        hinted_start(&mut harness);
        hinted_neutral(&mut harness, 1, time_of(1));
        hinted_covered(&mut harness, 2..=4, MaskHint::Unavailable);
        // Face A gone 200 ms after its last detection, inside the policy's
        // grace period (500 ms, `PolicyConfig::default`): it is held, its
        // region drawn as a blur, and the picture says so.
        let (sent, hint) = send_hinted(&mut harness, 5, time_of(4) + 200);
        assert_eq!(sent.policy, PolicyOutput::Holding, "{error:?}: {sent:?}");
        assert_eq!(hint, MaskHint::Unavailable, "{error:?}: {sent:?}");
        // Past the grace period the confirmed face is remembered, not held,
        // and with no face detected or held the face-lost setting (strong
        // blur) decides the whole frame: no region is drawn as a blur under
        // the hold, so the picture says nothing of masks.
        let (sent, hint) = send_hinted(&mut harness, 6, time_of(4) + 2_000);
        let lost = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        assert_eq!(sent.policy, lost, "{error:?}: {sent:?}");
        assert_eq!(hint, MaskHint::NoBlur, "{error:?}: {sent:?}");
        assert_eq!(harness.landmarker.builds(), 1, "{error:?}");
    }
}

#[test]
fn after_a_fatal_landmark_run_and_after_a_closing_the_picture_says_masks_are_unavailable() {
    let mut fatal = mask_hold(Setup {
        landmarks: script(|n| {
            if n == FIRST_RUN {
                LandmarkStep::Fail(POSE_FATAL)
            } else {
                LandmarkStep::Present
            }
        }),
        ..previewed()
    });
    hinted_start(&mut fatal);
    hinted_covered(&mut fatal, 1..=FIRST_RUN - 1, MaskHint::Blurred);
    hinted_neutral(&mut fatal, FIRST_RUN, time_of(FIRST_RUN));
    hinted_covered(
        &mut fatal,
        FIRST_RUN + 1..=FIRST_RUN + 2,
        MaskHint::Unavailable,
    );
    // A fatal run closes the stage at once: no build after it.
    assert_eq!(fatal.landmarker.builds(), 1);

    let mut closed = mask_hold(Setup {
        landmarks: script(retry_on_frames_4_to_6),
        ..previewed()
    });
    hinted_start(&mut closed);
    hinted_covered(&mut closed, 1..=FIRST_RUN - 1, MaskHint::Blurred);
    for n in FIRST_RUN..=6 {
        hinted_neutral(&mut closed, n, time_of(n));
    }
    hinted_covered(&mut closed, 7..=8, MaskHint::Unavailable);
}

#[test]
fn during_a_restarts_back_off_the_picture_says_blurred_not_unavailable() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| {
            if n == FIRST_RUN {
                LandmarkStep::Fail(POSE_RESTART)
            } else {
                LandmarkStep::Present
            }
        }),
        ..previewed()
    });
    hinted_start(&mut harness);
    hinted_covered(&mut harness, 1..=FIRST_RUN - 1, MaskHint::Blurred);
    hinted_neutral(&mut harness, FIRST_RUN, time_of(FIRST_RUN));
    // Within the back-off (30 s of capture time): blurred, no build.
    hinted_covered(
        &mut harness,
        FIRST_RUN + 1..=FIRST_RUN + 3,
        MaskHint::Blurred,
    );
    assert_eq!(harness.landmarker.builds(), 1);
    // A frame captured when the back-off has run out builds again.
    let after = FIRST_RUN + 4;
    send_hinted(&mut harness, after, time_of(FIRST_RUN) + 30_000);
    assert_eq!(harness.landmarker.builds(), 2);
}

#[test]
fn after_the_style_is_switched_off_and_on_the_picture_does_not_say_unavailable() {
    let mut harness = mask_hold(Setup {
        landmarker_builds: script(|k| (k == 0).then_some(POSE_FATAL)),
        ..previewed()
    });
    hinted_start(&mut harness);
    hinted_neutral(&mut harness, 1, time_of(1));
    hinted_covered(&mut harness, 2..=2, MaskHint::Unavailable);
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    hinted_covered(&mut harness, 3..=3, MaskHint::NoBlur);
    harness.pipeline().set_settings(mask_hold_settings());
    // Built afresh on frame 4; its faces are not masked yet, and the stage
    // works.
    hinted_covered(&mut harness, 4..=6, MaskHint::Blurred);
    assert_eq!(harness.landmarker.builds(), 2);
}

/// A loop whose landmark build failed (the stage closed) is stopped; a new
/// loop started with the same settings builds the landmarker again and
/// does not say masks are unavailable. The harness owns one loop, so the
/// two loops are two harnesses that share nothing: the closed state lives
/// in the loop's stages, and nothing of it outlives the loop.
#[test]
fn a_new_camera_start_builds_the_landmarker_again() {
    let mut closed = mask_hold(Setup {
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        ..previewed()
    });
    hinted_start(&mut closed);
    hinted_neutral(&mut closed, 1, time_of(1));
    hinted_covered(&mut closed, 2..=2, MaskHint::Unavailable);
    closed.finish();

    let mut started = mask_hold(previewed());
    hinted_start(&mut started);
    hinted_covered(&mut started, 1..=FIRST_RUN + 1, MaskHint::Blurred);
    assert_eq!(started.landmarker.builds(), 1);
}

/// The product's own settings (the Mask style) with the hold switched off
/// explicitly, a landmark build that would fail and a face in view: no
/// picture says anything of masks, and no landmarker is built. This is the
/// proof that nothing of the hint is reachable while `mask_hold` is false.
#[test]
fn with_the_hold_off_no_picture_says_blurred_or_unavailable() {
    let mut settings = garim_app::settings::UserSettings::default().pipeline(false);
    settings.render.mask_hold = false;
    let mut harness = Setup {
        settings,
        landmarker_builds: script(|_| Some(POSE_FATAL)),
        ..previewed()
    }
    .start();
    hinted_start(&mut harness);
    hinted_covered(&mut harness, 1..=8, MaskHint::NoBlur);
    assert_eq!(harness.landmarker.builds(), 0);
}

/// The product's default settings (the Mask style, its hold on) with no
/// landmark model: the build fails on frame 1, which is neutral, and from
/// then on every face is blurred, never bare, and the picture says masks
/// are unavailable. One build only.
#[test]
fn a_missing_landmark_model_sends_neutral_once_then_blurs_every_face() {
    let builds = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut make = garim_app::pipeline::landmark_factory_or_none(None);
    let counted = Arc::clone(&builds);
    let mut harness = Setup {
        settings: garim_app::settings::UserSettings::default().pipeline(false),
        ..previewed()
    }
    .start_with_landmarker(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        make()
    });
    hinted_start(&mut harness);
    hinted_neutral(&mut harness, 1, time_of(1));
    hinted_covered(&mut harness, 2..=8, MaskHint::Unavailable);
    for n in 2..=8 {
        assert_eq!(harness.cover.draws(n), [RegionDraw::Blur], "frame {n}");
    }
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

/// The product's default settings, a face followed, and the landmark run
/// on its first run failing: the neutral frame at once, as under the
/// tests' own hold settings (`mask_hold_sends_neutral_frame_when_landmarks_
/// error_or_time_out`), which differ from these in margin and colour only.
#[test]
fn the_products_default_settings_send_neutral_when_the_landmark_run_errors() {
    let mut harness = Setup {
        settings: garim_app::settings::UserSettings::default().pipeline(false),
        landmarks: script(|n| {
            if n == FIRST_RUN {
                LandmarkStep::Fail(POSE_RETRY)
            } else {
                LandmarkStep::Present
            }
        }),
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..FIRST_RUN {
        let sent = harness.send(n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    let sent = harness.send(FIRST_RUN, time_of(FIRST_RUN));
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy));
    assert_eq!(harness.landmarker.calls(), 1);
}

/// The user's settings under `style`, as the window hands them to the loop.
fn user_style(style: garim_core::CoverStyle) -> Settings {
    garim_app::settings::UserSettings {
        style,
        ..garim_app::settings::UserSettings::default()
    }
    .pipeline(false)
}

/// The loop runs under another style with a face in view; the style is
/// set to Mask and the landmarker's build does not return. While it is
/// held the neutral frame comes at the output limit (no frame made under
/// the old style is sent again after the first neutral one); after it
/// returns the face is blurred, never bare, until the gate lets it be
/// masked, which only a hold switched on by the style can do.
#[test]
fn a_slow_landmark_build_after_a_switch_to_mask_goes_neutral_and_never_sends_a_bare_face() {
    let track = READY_FACE.generate().1;
    let rect = READY_FACE.rect;
    let mut harness = Setup {
        settings: user_style(garim_core::CoverStyle::Mosaic),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        landmarker_build_holds: script(|k| k == 0),
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
    .start();
    let sent = sent_frame(&mut harness, 1, time_of(1));
    assert!(covered(&sent, 1, rect), "premise: {sent:?}");
    harness
        .pipeline()
        .set_settings(user_style(garim_core::CoverStyle::Mask));
    harness.deliver(2, time_of(2));
    harness.landmarker.wait_held(1);
    harness.skip_sent();
    // Frame 1 sent again may come first: it raced the build.
    let mut sent = harness.next();
    if frame_number(&sent.bytes) == Some(1) {
        sent = harness.next();
    }
    for neutral in [sent, harness.next()] {
        assert!(is_neutral(&neutral), "{neutral:?}");
        assert_eq!(frame_number(&neutral.bytes), None);
    }
    harness.landmarker.release();
    for n in 3..40 {
        let sent = sent_frame(&mut harness, n, time_of(n));
        if masked(&sent, n, &track) {
            return;
        }
        assert_eq!(bare_pixels(&sent, n, rect), 0, "frame {n}: {sent:?}");
        let policy = [PolicyOutput::Covered, PolicyOutput::Holding];
        assert!(policy.contains(&sent.policy), "frame {n}: {sent:?}");
        assert_eq!(harness.cover.draws(n), [RegionDraw::Blur], "frame {n}");
    }
    panic!("the face was never masked after the switch");
}

/// A stand under the Mask style; the user then picks another style. The
/// next frame sent is the live capture of its own frame, covered, never
/// the kept picture.
#[test]
fn leaving_the_mask_style_during_a_stand_sends_a_live_frame_next() {
    let rect = READY_FACE.rect;
    let mut harness = Setup {
        verdicts: script(masked_on_the_first_run),
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
    .start();
    harness.next();
    for n in 1..=FIRST_RUN {
        harness.send(n, time_of(n));
    }
    let masked_draw = [RegionDraw::Mask(Slot::First)];
    assert_eq!(harness.cover.draws(FIRST_RUN), masked_draw, "premise");
    harness.deliver(STOOD, time_of(STOOD));
    let stood = harness.next_composed();
    assert_eq!(frame_number(&stood.bytes), Some(FIRST_RUN), "premise");
    harness.wait_status(|status| status.published_stood);
    harness
        .pipeline()
        .set_settings(user_style(garim_core::CoverStyle::Mosaic));
    let n = STOOD + 1;
    let sent = harness.send(n, time_of(n));
    assert!(covered(&sent, n, rect), "{sent:?}");
    assert!(!harness.cover.stand_requested(n));
}

/// 마지막 장면에서 멈추기 under the default style (Mask, its hold on). The
/// hold keeps every live `Covered` and `Holding` frame (`garim-render`'s
/// `FrameCover::keep`), and the freeze may send only a kept frame whose
/// regions were all detected (`Kept::for_freeze`). The `Holding` frames
/// of the grace period are kept last, so when the face is lost the freeze
/// has no frame it may send and the solid cover goes out, reported as the
/// whole-frame cover (ADR-0004's amendment names this a known cost). No
/// frame shows the camera's face.
#[test]
fn the_freeze_under_the_default_style_sends_the_solid_cover_after_a_brief_loss_never_a_bare_face() {
    let settings = garim_app::settings::UserSettings {
        face_lost: garim_app::settings::FaceLost::Freeze,
        ..garim_app::settings::UserSettings::default()
    }
    .pipeline(false);
    assert!(settings.render.mask_hold && settings.render.keep_covered);
    let mut harness = Setup {
        detect: script(face_then_nobody),
        settings,
        ..Setup::default()
    }
    .start();
    harness.next();
    for n in 1..=4 {
        let sent = harness.send(n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        assert_eq!(harness.cover.draws(n), [RegionDraw::Blur], "frame {n}");
    }
    // Inside the policy's grace period (500 ms): held, its region blurred.
    for (n, millis) in [(5, time_of(4) + 200), (6, time_of(4) + 400)] {
        let sent = harness.send(n, millis);
        assert_eq!(sent.policy, PolicyOutput::Holding, "frame {n}: {sent:?}");
        assert_eq!(bare_pixels(&sent, n, face_a()), 0, "frame {n}");
    }
    // Past it: no frame the freeze may send, so the solid cover.
    let solid = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
    for (n, millis) in [(7, time_of(4) + 2_000), (8, time_of(4) + 2_100)] {
        let sent = harness.send(n, millis);
        assert_eq!(sent.policy, solid, "frame {n}: {sent:?}");
        assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK), "frame {n}");
        assert_eq!(bare_pixels(&sent, n, whole_frame()), 0, "frame {n}");
    }
}

#[test]
fn a_panic_in_the_landmark_run_sends_neutral_and_the_landmarker_is_rebuilt() {
    assert_a_panic_sends_neutral_and_the_landmarker_is_rebuilt(LandmarkStep::PanicInRun);
}

#[test]
fn a_panic_in_frame_done_sends_neutral_and_the_loop_goes_on() {
    assert_a_panic_sends_neutral_and_the_landmarker_is_rebuilt(LandmarkStep::PanicInFrameDone);
}

/// Frame 4's landmark step `panic` panics; the frames after go on covered,
/// with a landmarker built again.
fn assert_a_panic_sends_neutral_and_the_landmarker_is_rebuilt(panic: LandmarkStep) {
    let mut harness = mask_hold(Setup {
        landmarks: script(move |n| {
            if n == FIRST_RUN {
                panic
            } else {
                LandmarkStep::Present
            }
        }),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    });
    for n in 1..FIRST_RUN {
        sent_frame(&mut harness, n, time_of(n));
    }
    harness.deliver(FIRST_RUN, time_of(FIRST_RUN));
    harness.landmarker.wait_frame(FIRST_RUN);
    harness.skip_sent();
    // A frame sent again before the panic may come first; none after it.
    harness.next_matching(is_neutral);
    assert!(
        !harness.next_resent().1,
        "frame 3 was sent again after the panic"
    );
    let sent = sent_frame(&mut harness, 5, time_of(5));
    assert!(covered(&sent, 5, face_a()), "{sent:?}");
    assert_eq!(harness.landmarker.builds(), 2);
    assert_eq!(harness.landmarker.alive(), 1);
}

// The follower holds nothing after each path below: the next crop of the
// same face is its DETECTION crop. The positive control shows that a face
// followed twice gets a tracked crop, so each of these would see a tracked
// crop if what follows the path did not forget. Unless a test says
// otherwise, the path keeps the same capture generation and the same track
// id, the capture time advances by less than one capture timeout (30 s
// here; the gap rule does not clear), and the track is confirmed before the
// crop is read: then only the clear after a frame that was not followed
// forgets the face.

#[test]
fn a_face_followed_twice_gets_a_tracked_crop() {
    let mut harness = mask_hold(Setup::default());
    followed_through(&mut harness, FIRST_RUN + 1);
    assert!(crop_of(&harness, FIRST_RUN).is_detection_crop_of(face_a()));
    assert!(!crop_of(&harness, FIRST_RUN + 1).is_detection_crop_of(face_a()));
}

#[test]
fn a_capture_timeout_forgets_the_followed_faces() {
    // The policy lists no target on the frame right after the timeout; that
    // frame is followed with no target, which by the follower's own rule
    // forgets too. This pins the path's outcome; that the clear after the
    // unfollowed timeout alone forgets is pinned in `inference.rs`
    // (`a_capture_timeout_clears_the_follower`).
    let mut harness = mask_hold(Setup::default());
    followed_through(&mut harness, 5);
    harness.fail(TIMEOUT);
    assert!(is_neutral(&harness.next()));
    assert!(first_crop_from(&mut harness, 6, time_of(6)).is_detection_crop_of(face_a()));
}

#[test]
fn a_capture_error_forgets_the_followed_faces() {
    // As for the timeout: the policy lists no target on the frame right
    // after the error, and that followed frame forgets by the follower's
    // own rule too; `a_capture_error_clears_the_follower` in
    // `inference.rs` pins the clear. A `Retry` recovery, so the loop does
    // not pause.
    let mut harness = mask_hold(Setup::default());
    followed_through(&mut harness, 5);
    harness.fail(StageError {
        stage: Stage::Capture(CaptureErrorKind::Other),
        recovery: Recovery::Retry,
    });
    assert!(is_neutral(&harness.next()));
    assert!(first_crop_from(&mut harness, 6, time_of(6)).is_detection_crop_of(face_a()));
}

#[test]
fn a_detect_error_under_the_mask_hold_forgets_the_followed_faces() {
    // Fails without the clear: a detect error leaves the tracker as it was
    // and makes only its own frame neutral; frame 7 lists the same track.
    let mut harness = mask_hold(Setup {
        detect: script(|n| {
            if n == 6 {
                Step::Fail(DETECT_RETRY)
            } else {
                one(face_a())
            }
        }),
        ..Setup::default()
    });
    followed_through(&mut harness, 5);
    assert!(is_neutral(&harness.send(6, time_of(6))));
    harness.send(7, time_of(7));
    assert!(crop_of(&harness, 7).is_detection_crop_of(face_a()));
}

#[test]
fn a_tracker_error_under_the_mask_hold_forgets_the_followed_faces() {
    // The tracker's error drops every track, so the face comes back under a
    // new id; and the refused frame is followed with no target, which by
    // the follower's own rule forgets every face. This pins the path's
    // outcome; the clear after an unfollowed frame is not what forgets here.
    let (seen, refused) = mpsc::channel();
    let make = move || {
        Ok(Crowd {
            crowded: 6,
            seen: seen.clone(),
            out: Vec::with_capacity(garim_core::CoverPolicy::MAX_FACES + 1),
        })
    };
    let mut harness = Setup {
        settings: mask_hold_settings(),
        ..Setup::default()
    }
    .start_with_detector(make);
    followed_through(&mut harness, 5);
    assert!(is_neutral(&harness.send(6, time_of(6))));
    refused.recv_timeout(GUARD).unwrap();
    assert!(first_crop_from(&mut harness, 7, time_of(7)).is_detection_crop_of(face_a()));
}

#[test]
fn after_a_landmark_restart_the_next_crop_is_the_detection_crop() {
    // The run's error makes the follower forget every face by its own rule,
    // and a new landmarker is built only a capture timeout of capture time
    // later. This pins the path's outcome; the clear after an unfollowed
    // frame is not what forgets here.
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| {
            if n == 6 {
                LandmarkStep::Fail(POSE_RESTART)
            } else {
                LandmarkStep::Present
            }
        }),
        ..Setup::default()
    });
    followed_through(&mut harness, 5);
    assert!(is_neutral(&harness.send(6, time_of(6))));
    let crop = first_crop_from(&mut harness, 7, time_of(6) + 30_000);
    assert!(crop.is_detection_crop_of(face_a()));
    assert_eq!(harness.landmarker.builds(), 2);
}

#[test]
fn a_style_change_away_from_the_mask_forgets_the_followed_faces() {
    // Fails without the clear: frame 6, off the style, is not followed, and
    // frame 7, back under it, lists the same track 200 ms after frame 5.
    let mut harness = mask_hold(Setup::default());
    followed_through(&mut harness, 5);
    let mut mosaic = mask_hold_settings();
    mosaic.render.style = garim_core::CoverStyle::Mosaic;
    harness.pipeline().set_settings(mosaic);
    assert!(covered(&harness.send(6, time_of(6)), 6, face_a()));
    assert!(harness.landmarker.crops_of(6).is_empty());
    harness.pipeline().set_settings(mask_hold_settings());
    harness.send(7, time_of(7));
    assert!(crop_of(&harness, 7).is_detection_crop_of(face_a()));
}

#[test]
fn a_device_switch_under_the_mask_hold_starts_landmarks_from_the_detection() {
    // A new capture generation: the follower forgets by its own rule (and
    // the tracker starts its ids again). This pins the path's outcome; the
    // clear after an unfollowed frame is not what forgets here.
    let other_device = FrameSize::new(WIDTH, HEIGHT + 4).unwrap();
    let mut harness = mask_hold(Setup::default());
    followed_through(&mut harness, 5);
    let mut crop = None;
    for n in 6..26 {
        harness.deliver_from(n, time_of(n), other_device);
        harness.next();
        if let Some(first) = harness.landmarker.crops_of(n).first() {
            crop = Some(*first);
            break;
        }
    }
    assert!(crop.unwrap().is_detection_crop_of(face_a()));
}

#[test]
fn a_frame_long_after_the_last_followed_one_starts_from_its_detection() {
    // Frame 6 comes more than one capture timeout (500 ms) after frame 5
    // and within the tracker's lost-track buffer (1 s), so the same track
    // is listed. The detector holds every frame until the next one waits in
    // the capture's mailbox, so the inference thread is never idle: no
    // capture timeout fires, so only the gap rule can forget the face, and
    // no timeout's pair can replace pair 6 in the hand-off to the output
    // thread. Frame 7 stays held (the harness releases it when dropped), so
    // its pair never follows pair 6 either; it is captured 100 ms after
    // frame 6, which keeps pair 6 inside the output's age bound.
    // Each pair up to 5 is waited for, while the next frame is held, before
    // a further frame is delivered: the capture's pool has three slots, and
    // a frame delivered while they are all held (older frames with the
    // output thread, a pair waiting for it, a frame in the detector) would
    // be dropped, leaving the inference thread idle. The wait cannot be
    // spoilt: with the inference thread held, nothing replaces the pair.
    let mut harness = mask_hold(Setup {
        detect: script(held_frames),
        limits: Limits {
            capture_timeout: Duration::from_millis(500),
            output_limit: Duration::from_secs(60),
        },
        ..Setup::default()
    });
    harness.deliver(1, time_of(1));
    harness.detector.wait_held(1);
    for n in 2..=5 {
        harness.deliver(n, time_of(n));
        harness.detector.release();
        harness.detector.wait_held(u64::from(n));
        harness.next_matching(|sent| frame_number(&sent.bytes) == Some(n - 1));
    }
    let late = time_of(5) + 501;
    harness.deliver(6, late);
    harness.detector.release();
    harness.detector.wait_held(6);
    harness.next_matching(|sent| frame_number(&sent.bytes) == Some(5));
    harness.deliver(7, late + 100);
    harness.detector.release();
    harness.detector.wait_held(7);
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(6));
    assert!(covered(&sent, 6, face_a()), "{sent:?}");
    assert!(!crop_of(&harness, 5).is_detection_crop_of(face_a()));
    assert!(crop_of(&harness, 6).is_detection_crop_of(face_a()));
}

// The mask gate: its verdict for each face with landmarks decides whether
// the face is planned masked, and so whether the picture stands. The product
// answers every face not ready; these tests script the verdicts
// (`Setup.verdicts`) and read the plans the cover was handed from its probe.
// The scripted gate gives no pose, so the renderer draws a `Mask` region as
// a blur up to the hold's first mask, and leaves it as the frame after it
// (ADR-0004's amendment of 2026-12-21).

/// Face A answered ready on its first run, not ready on every other frame:
/// masked on frame [`FIRST_RUN`], then the policy asks to stand.
fn masked_on_the_first_run(n: u32) -> [GateStep; 2] {
    if n == FIRST_RUN {
        [GateStep::Ready; 2]
    } else {
        [GateStep::NotReady; 2]
    }
}

/// The frame after [`FIRST_RUN`], the first that stands.
const STOOD: u32 = FIRST_RUN + 1;

/// Sends the start-up frame and frames 1 to [`FIRST_RUN`] covered, face A
/// masked on the last; then frame [`STOOD`], which stands: what is sent is
/// frame [`FIRST_RUN`]'s picture again. Returns that stood frame.
fn stood_after_the_first_run(harness: &mut Harness) -> Sent {
    followed_through(harness, FIRST_RUN);
    let masked = [RegionDraw::Mask(Slot::First)];
    assert_eq!(harness.cover.draws(FIRST_RUN), masked);
    harness.deliver(STOOD, time_of(STOOD));
    // Composed, not frame 4 sent again: both carry frame 4's picture.
    let stood = harness.next_composed();
    assert_eq!(frame_number(&stood.bytes), Some(FIRST_RUN), "{stood:?}");
    assert!(harness.cover.stand_requested(STOOD));
    harness.wait_status(|status| status.published_stood);
    stood
}

#[test]
fn the_gate_is_asked_once_for_each_face_with_landmarks_and_never_for_one_without() {
    // Face A alone has landmarks on frames 4 and 5, face B alone on 6 and 7.
    let mut harness = mask_hold(Setup {
        detect: script(|_| Step::Faces([Some(face_a()), Some(face_b())])),
        face_landmarks: Some(script(|n| {
            let (present, absent) = (LandmarkStep::Present, LandmarkStep::Absent);
            if n <= 5 {
                [present, absent]
            } else {
                [absent, present]
            }
        })),
        ..Setup::default()
    });
    harness.next();
    for n in 1..=7 {
        harness.send(n, time_of(n));
    }
    for n in 1..FIRST_RUN {
        assert_eq!(harness.gate.asked(n), 0, "frame {n}");
    }
    for n in FIRST_RUN..=7 {
        assert_eq!(harness.landmarker.crops_of(n).len(), 2, "frame {n}");
        assert_eq!(harness.gate.asked(n), 1, "frame {n}");
        // The present face's own points, not the other's.
        let present = usize::from(n > 5);
        assert_eq!(harness.gate.points_of(n), [present], "frame {n}");
    }
}

#[test]
fn a_ready_verdict_plans_a_mask_region_and_a_not_ready_one_a_blur() {
    let mut harness = mask_hold(Setup {
        verdicts: script(|n| {
            if n > FIRST_RUN {
                [GateStep::Ready; 2]
            } else {
                [GateStep::NotReady; 2]
            }
        }),
        ..Setup::default()
    });
    followed_through(&mut harness, FIRST_RUN + 2);
    assert_eq!(harness.cover.draws(FIRST_RUN), [RegionDraw::Blur]);
    for n in FIRST_RUN + 1..=FIRST_RUN + 2 {
        let masked = [RegionDraw::Mask(Slot::First)];
        assert_eq!(harness.cover.draws(n), masked, "frame {n}");
    }
}

#[test]
fn a_ready_verdict_without_ready_to_start_starts_no_mask_and_keeps_one_already_shown() {
    let mut harness = mask_hold(Setup {
        verdicts: script(|n| match n {
            4 | 6 => [GateStep::Keep; 2],
            5 => [GateStep::Ready; 2],
            _ => [GateStep::NotReady; 2],
        }),
        ..Setup::default()
    });
    followed_through(&mut harness, 6);
    let masked = [RegionDraw::Mask(Slot::First)];
    assert_eq!(harness.cover.draws(4), [RegionDraw::Blur], "not started");
    assert_eq!(harness.cover.draws(5), masked, "started");
    assert_eq!(harness.cover.draws(6), masked, "kept");
}

#[test]
fn a_panic_in_the_gate_sends_neutral_and_the_loop_goes_on() {
    let mut harness = mask_hold(Setup {
        verdicts: script(|n| {
            if n == FIRST_RUN {
                [GateStep::Panic; 2]
            } else {
                [GateStep::NotReady; 2]
            }
        }),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    });
    for n in 1..FIRST_RUN {
        sent_frame(&mut harness, n, time_of(n));
    }
    harness.deliver(FIRST_RUN, time_of(FIRST_RUN));
    harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    assert_eq!(harness.gate.asked(FIRST_RUN), 1);
    harness.skip_sent();
    // A frame sent again before the panic may come first; none after it.
    harness.next_matching(is_neutral);
    assert!(
        !harness.next_resent().1,
        "frame 3 was sent again after the panic"
    );
    let sent = sent_frame(&mut harness, 5, time_of(5));
    assert!(covered(&sent, 5, face_a()), "{sent:?}");
    assert_eq!(harness.landmarker.builds(), 2);
}

#[test]
fn a_gate_that_panics_every_time_closes_the_landmark_stage_after_three_panics() {
    // Each panic rebuilds the tracker, so face A needs its confirmation
    // frames again: its runs come on frames 4, 8 and 12.
    let mut harness = mask_hold(Setup {
        verdicts: script(|_| [GateStep::Panic; 2]),
        ..Setup::default()
    });
    harness.next();
    for panicked in [FIRST_RUN, 2 * FIRST_RUN, 3 * FIRST_RUN] {
        for n in panicked + 1 - FIRST_RUN..panicked {
            let sent = harness.send(n, time_of(n));
            assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        }
        harness.deliver(panicked, time_of(panicked));
        harness.landmarker.wait_frame(panicked);
        harness.wait_status(|status| status.inference == InferenceState::Unavailable);
    }
    blurred_without_runs(&mut harness, 13..=16, time_of(13));
    assert_eq!(harness.landmarker.builds(), 3);
    assert_eq!(harness.gate.total(), 3);
}

#[test]
fn a_stood_frame_is_not_held() {
    let mut harness = mask_hold(Setup {
        detect: script(|n| {
            if n == STOOD + 1 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        verdicts: script(masked_on_the_first_run),
        limits: PATIENT,
        ..Setup::default()
    });
    stood_after_the_first_run(&mut harness);
    harness.deliver(STOOD + 1, time_of(STOOD + 1));
    harness.detector.wait_held(1);
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

#[test]
fn a_stand_pair_drawn_live_may_be_held() {
    // A new colour rebuilds the cover, which has no kept frame and so
    // draws frame 6's request live; frame 6 is planned after the change,
    // under the settings current when it is sent.
    let live_at = STOOD + 1;
    let mut harness = mask_hold(Setup {
        detect: script(move |n| {
            if n == live_at + 1 {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        verdicts: script(masked_on_the_first_run),
        limits: PATIENT,
        ..Setup::default()
    });
    stood_after_the_first_run(&mut harness);
    let mut other = mask_hold_settings();
    other.render.colour = OTHER_COLOUR;
    harness.pipeline().set_settings(other);
    let live = harness.send(live_at, time_of(live_at));
    assert!(harness.cover.stand_requested(live_at));
    // After the hold's first mask (frame 4) face A, not ready, is left as
    // the frame (ADR-0004's amendment of 2026-12-21).
    assert!(left_as_the_frame(&live, live_at, face_a()), "{live:?}");
    let status = harness.wait_status(|status| !status.published_stood);
    assert!(status.published_unmasked, "not reported unmasked");
    harness.deliver(live_at + 1, time_of(live_at + 1));
    harness.detector.wait_held(1);
    let (again, resent) = harness.next_resent();
    assert!(resent, "{again:?}");
    assert_eq!(again.bytes, live.bytes);
}

/// The window's default settings under the whole-frame cover with picture
/// `id` named and the background effect off. The product names a picture
/// only under the background effect 이미지 (`UserSettings::pipeline_with`);
/// this sets `render.picture` directly so that a pick changes the render
/// settings while the frame keeps the camera picture, whose frame-number
/// tag these helpers read (the background effect would overwrite it).
fn picture_named(id: std::num::NonZeroU8) -> Settings {
    let mut settings = garim_app::settings::UserSettings::default().pipeline_with(Some(id), None);
    settings.face_lost = FaceLostSetting::WholeFrameCover;
    assert_eq!(
        settings.render.background,
        garim_render::BackgroundEffect::None,
        "premise"
    );
    settings.render.picture = Some(id);
    settings
}

/// A picture picked in the window while one is in use changes the render
/// settings, so the loop builds a new cover, which has no kept frame: the
/// frame after the pick is live, never the kept picture. Face A, masked
/// on the hold's first mask and not ready since, is left as the frame
/// there and reported unmasked: the closed design's cost 3 ("the picture
/// cannot stand, and such a face is bare at once, when no kept frame fits:
/// after a change of the look's settings", ADR-0004's amendment of
/// 2026-12-21).
#[test]
fn a_pick_during_a_stand_shows_that_face_as_the_frame() {
    use garim_app::artwork::BackgroundPicture;
    let first = BackgroundPicture::default().id();
    let mut harness = Setup {
        settings: picture_named(first),
        verdicts: script(masked_on_the_first_run),
        ..Setup::default()
    }
    .start();
    stood_after_the_first_run(&mut harness);
    let cool_living = BackgroundPicture::CoolLiving;
    harness
        .pipeline()
        .set_settings(picture_named(cool_living.id()));
    let live_at = STOOD + 1;
    let live = harness.send(live_at, time_of(live_at));
    assert!(harness.cover.stand_requested(live_at), "premise");
    assert!(left_as_the_frame(&live, live_at, face_a()), "{live:?}");
    let status = harness.wait_status(|status| !status.published_stood);
    assert!(status.published_unmasked, "not reported unmasked");
}

#[test]
fn a_late_stand_pair_never_sends_a_kept_frame_past_the_output_limit() {
    let mut harness = mask_hold(Setup {
        detect: script(|n| {
            if n == STOOD {
                Step::Hold([Some(face_a()), None])
            } else {
                one(face_a())
            }
        }),
        verdicts: script(masked_on_the_first_run),
        limits: PATIENT,
        ..Setup::default()
    });
    followed_through(&mut harness, FIRST_RUN);
    let masked = [RegionDraw::Mask(Slot::First)];
    assert_eq!(
        harness.cover.draws(FIRST_RUN),
        masked,
        "no stand would follow"
    );
    harness.deliver(STOOD, time_of(STOOD));
    harness.detector.wait_held(1);
    // Older than the output limit, inside the bound.
    harness.set_clock(time_of(STOOD) + 950);
    let from = harness.observer.sent();
    harness.detector.release();
    harness.wait_status(|status| status.late == 1);
    let composed = composed_since(&harness, from);
    assert!(
        composed
            .iter()
            .all(|sent| frame_number(&sent.bytes) != Some(FIRST_RUN)),
        "{composed:?}"
    );
    // The stand runs on across the dropped pair: the next frame asks to
    // stand and is sent as frame 4's picture. Captured 100 ms after frame
    // 5, inside the policy's grace period (500 ms), so face A's record is
    // still detected; and 850 ms before the clock (which stays at 1450 ms),
    // inside the output limit (900 ms), so it is sent.
    harness.deliver(STOOD + 1, time_of(STOOD + 1));
    let stood = (0..40)
        .map(|_| harness.next_resent())
        .find(|(sent, resent)| !resent && frame_number(&sent.bytes) == Some(FIRST_RUN));
    assert!(stood.is_some(), "frame 4's picture was not composed again");
    assert!(harness.cover.stand_requested(STOOD + 1));
}

#[test]
fn a_stand_pair_that_turns_late_while_drawn_is_neutral() {
    let mut harness = mask_hold(Setup {
        cover: script(|n| {
            if n == STOOD {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        verdicts: script(masked_on_the_first_run),
        limits: PATIENT,
        ..Setup::default()
    });
    followed_through(&mut harness, FIRST_RUN);
    harness.deliver(STOOD, time_of(STOOD));
    harness.cover.wait_held(1);
    assert!(harness.cover.stand_requested(STOOD));
    // Older than the output limit while drawn, inside the bound.
    harness.set_clock(time_of(STOOD) + 901);
    harness.skip_sent();
    harness.cover.release();
    let sent = harness.next_composed();
    assert!(is_neutral(&sent), "{sent:?}");
    let late = Some(Fallback::CoverFailed(OUTPUT_RETRY));
    assert_eq!(sent.fallback, late);
    let status = harness.wait_status(|status| status.fallback == late);
    assert!(!status.published_stood);
}

#[test]
fn a_style_change_away_from_the_mask_plans_no_stand_request() {
    let mut harness = mask_hold(Setup {
        verdicts: script(masked_on_the_first_run),
        ..Setup::default()
    });
    stood_after_the_first_run(&mut harness);
    let mut mosaic = mask_hold_settings();
    mosaic.render.style = garim_core::CoverStyle::Mosaic;
    harness.pipeline().set_settings(mosaic);
    // Delivered after the change, so planned under it.
    for n in STOOD + 1..=STOOD + 3 {
        let sent = harness.send(n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        assert!(!harness.cover.stand_requested(n), "frame {n}");
    }
}

#[test]
fn the_switch_without_the_mask_style_and_the_style_without_the_switch_plan_no_request() {
    let mut switch_only = mask_hold_settings();
    switch_only.render.style = garim_core::CoverStyle::Mosaic;
    let mut style_only = mask_hold_settings();
    style_only.render.mask_hold = false;
    for settings in [switch_only, style_only] {
        let mut harness = Setup {
            settings,
            verdicts: script(masked_on_the_first_run),
            ..Setup::default()
        }
        .start();
        harness.next();
        for n in 1..=STOOD + 2 {
            let sent = harness.send(n, time_of(n));
            assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
            assert!(!harness.cover.stand_requested(n), "frame {n}: {settings:?}");
        }
        assert_eq!(harness.gate.total(), 0, "{settings:?}");
    }
}

/// Sends frames `range` and asserts each is face A blurred live: its own
/// picture, a blur region, no stand request.
fn blurred_live(harness: &mut Harness, range: std::ops::RangeInclusive<u32>) {
    for n in range {
        let sent = harness.send(n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
        assert_eq!(harness.cover.draws(n), [RegionDraw::Blur], "frame {n}");
        assert!(!harness.cover.stand_requested(n), "frame {n}");
    }
}

#[test]
fn a_masked_face_whose_landmarker_fails_goes_neutral_and_no_stand_follows() {
    // Frame 5's run fails with `Restart` while face A holds its slot; the
    // landmarker is not built again for a capture timeout (30 s).
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| {
            if n == STOOD {
                LandmarkStep::Fail(POSE_RESTART)
            } else {
                LandmarkStep::Present
            }
        }),
        verdicts: script(masked_on_the_first_run),
        ..Setup::default()
    });
    followed_through(&mut harness, FIRST_RUN);
    assert_eq!(
        harness.cover.draws(FIRST_RUN),
        [RegionDraw::Mask(Slot::First)]
    );
    let sent = harness.send(STOOD, time_of(STOOD));
    assert!(is_neutral(&sent), "{sent:?}");
    // A failed run gives no landmarks, so the gate is not asked.
    assert_eq!(harness.gate.asked(STOOD), 0);
    blurred_live(&mut harness, STOOD + 1..=STOOD + 3);
    assert_eq!(harness.landmarker.builds(), 1);
}

#[test]
fn a_face_masked_before_the_stage_fails_is_blurred_live_after_it() {
    // Closed: three counted `Retry`s on frames 5 to 7. Then off the style
    // and on again, where the build on the first frame back (the second
    // build) fails for good.
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| match n {
            5..=7 => LandmarkStep::Fail(POSE_RETRY),
            _ => LandmarkStep::Present,
        }),
        landmarker_builds: script(|k| (k == 1).then_some(POSE_FATAL)),
        verdicts: script(masked_on_the_first_run),
        ..Setup::default()
    });
    followed_through(&mut harness, FIRST_RUN);
    let masked = [RegionDraw::Mask(Slot::First)];
    assert_eq!(harness.cover.draws(FIRST_RUN), masked);
    for n in 5..=7 {
        let sent = harness.send(n, time_of(n));
        assert!(is_neutral(&sent), "frame {n}: {sent:?}");
    }
    blurred_live(&mut harness, 8..=10);
    // The runs of frames 4 to 7 and none after.
    assert_eq!(harness.landmarker.calls(), 4);
    let sent = off_and_on_again(&mut harness, 11);
    assert!(is_neutral(&sent), "frame 12: {sent:?}");
    blurred_live(&mut harness, 13..=15);
    assert_eq!(harness.landmarker.calls(), 4);
}

#[test]
fn a_stood_frame_is_never_sent_again_behind_a_hung_landmark_run() {
    let mut harness = mask_hold(Setup {
        landmarks: script(|n| {
            if n == STOOD + 1 {
                LandmarkStep::Hold
            } else {
                LandmarkStep::Present
            }
        }),
        verdicts: script(masked_on_the_first_run),
        limits: PATIENT,
        ..Setup::default()
    });
    stood_after_the_first_run(&mut harness);
    harness.deliver(STOOD + 1, time_of(STOOD + 1));
    harness.landmarker.wait_held(1);
    let (sent, resent) = harness.next_resent();
    assert!(!resent && is_neutral(&sent), "{sent:?}");
}

// The product's gate inside the loop: `GateStep::Real` asks the product's
// own `MaskReady` under the settings' kind (`garim_vision::mask_ready` and the
// nose-and-mouth test on the shipped mask), on frontal faces from
// `garim_vision`'s generator whose measures and verdicts through both gates
// `GeneratedFace::generate` asserts before each loop starts. Each frame's
// face is checked by its own box; the gate's answers are read from its
// per-frame record and the plans from the cover's probe.

/// Sends the start-up frame and frames 1 to `last`, frame `n` showing
/// `faces[which(n)]`, each with no bare pixel in that face's box.
fn sent_covered(
    harness: &mut Harness,
    faces: &[&GeneratedFace],
    which: fn(u32) -> usize,
    last: u32,
) {
    harness.next();
    for n in 1..=last {
        let sent = harness.send(n, time_of(n));
        let face = faces[which(n)].rect;
        assert!(covered(&sent, n, face), "frame {n}: {sent:?}");
    }
}

/// The status once frame `n` (sent after the start-up frame, none other
/// between) is counted: its flags are frame `n`'s.
fn status_of_frame(harness: &Harness, n: u32) -> Status {
    let status = harness.wait_status(|status| status.sent > u64::from(n));
    assert_eq!(
        status.sent,
        u64::from(n) + 1,
        "frame {n}: another frame was sent"
    );
    status
}

/// As [`sent_covered`], except that from [`FIRST_RUN`] on, where the gate
/// lets the face keep or start a mask, frame `n` must show it masked
/// (`masked`, at the detector's nose and mouth corners of
/// `tracks[which(n)]`) with the cover's blur flag false.
fn sent_masked_from_the_first_run(
    harness: &mut Harness,
    faces: &[&GeneratedFace],
    which: fn(u32) -> usize,
    last: u32,
) {
    let tracks: Vec<_> = faces.iter().map(|face| face.generate().1).collect();
    harness.next();
    for n in 1..=last {
        let sent = harness.send(n, time_of(n));
        if n < FIRST_RUN {
            assert!(
                covered(&sent, n, faces[which(n)].rect),
                "frame {n}: {sent:?}"
            );
        } else {
            assert!(masked(&sent, n, &tracks[which(n)]), "frame {n}: {sent:?}");
            let flag = status_of_frame(harness, n).published_mask_blurred;
            assert!(!flag, "frame {n}: the cover blurred the mask");
        }
    }
}

/// The gate's recorded answers for frames 1 to `last`.
fn verdicts_through(harness: &Harness, last: u32) -> Vec<Verdict> {
    (1..=last).map(|n| harness.gate.verdict(n)).collect()
}

/// The last frame the gate tests below send.
const REAL_LAST: u32 = 8;

/// Frames before [`FIRST_RUN`] have no landmarks, so the gate is not asked.
fn not_asked_before_the_first_run(harness: &Harness) {
    for n in 1..FIRST_RUN {
        assert_eq!(harness.gate.verdict(n), Verdict::NotAsked, "frame {n}");
    }
}

#[test]
fn the_real_gate_masks_a_plausible_face_and_blurs_one_it_refuses() {
    let cases = [
        (&READY_FACE, RegionDraw::Mask(Slot::First)),
        (&REFUSED_FACE, RegionDraw::Blur),
    ];
    for (face, draw) in cases {
        let faces = [face];
        let mut harness = real_gate_setup(&faces, |_| 0).start();
        // A masked face shows its eyes by design; a refused one is blurred
        // over its whole box.
        if draw == RegionDraw::Blur {
            sent_covered(&mut harness, &faces, |_| 0, REAL_LAST);
        } else {
            sent_masked_from_the_first_run(&mut harness, &faces, |_| 0, REAL_LAST);
        }
        not_asked_before_the_first_run(&harness);
        for n in FIRST_RUN..=REAL_LAST {
            assert_eq!(harness.gate.verdict(n), face.product_verdict, "frame {n}");
            assert_eq!(harness.cover.draws(n), [draw], "frame {n}");
            assert!(!harness.cover.stand_requested(n), "frame {n}");
        }
    }
}

#[test]
fn the_real_gate_never_starts_a_mask_on_a_face_that_may_only_keep_one() {
    let faces = [&KEEP_ONLY_FACE];
    let mut harness = real_gate_setup(&faces, |_| 0).start();
    sent_covered(&mut harness, &faces, |_| 0, REAL_LAST);
    not_asked_before_the_first_run(&harness);
    for n in FIRST_RUN..=REAL_LAST {
        let verdict = KEEP_ONLY_FACE.product_verdict;
        assert_eq!(harness.gate.verdict(n), verdict, "frame {n}");
        assert!(!harness.cover.stand_requested(n), "frame {n}");
    }
    for n in 1..=REAL_LAST {
        assert_eq!(harness.cover.draws(n), [RegionDraw::Blur], "frame {n}");
    }
}

/// A face `mask_ready` would mask but whose detector's nose lies off the
/// mask: the product's gate refuses it on every frame, and the face is
/// drawn blurred, never with a mask, never bare and never neutral.
/// "Blurred" is read from the cover's record of what it was asked to draw
/// (`cover.draws`), "not bare" from the count of bare pixels in the face's
/// box (`covered`), "not neutral" from the sent frame.
#[test]
fn a_face_the_nose_test_refuses_is_blurred_not_neutral() {
    let faces = [&NOSE_OUT_FACE];
    let mut harness = real_gate_setup(&faces, |_| 0).start();
    harness.next();
    for n in 1..=REAL_LAST {
        let sent = harness.send(n, time_of(n));
        assert!(!is_neutral(&sent), "frame {n}");
        assert!(covered(&sent, n, NOSE_OUT_FACE.rect), "frame {n}: {sent:?}");
    }
    not_asked_before_the_first_run(&harness);
    for n in FIRST_RUN..=REAL_LAST {
        assert_eq!(harness.gate.verdict(n), Verdict::NotReady, "frame {n}");
        assert!(!harness.cover.stand_requested(n), "frame {n}");
    }
    for n in 1..=REAL_LAST {
        assert_eq!(harness.cover.draws(n), [RegionDraw::Blur], "frame {n}");
    }
}

/// The landmark model finds nothing on the face the nose test would
/// refuse: the gate is never asked, and the face is blurred as under any
/// gate (the composed gate leaves this path alone). Under each mask kind.
#[test]
fn nose_test_follows_cover_policy_when_model_returns_nothing() {
    for kind in [MaskKind::Dental, MaskKind::ThreePanel] {
        nose_test_follows_cover_policy_when_model_returns_nothing_under(kind);
    }
}

fn nose_test_follows_cover_policy_when_model_returns_nothing_under(kind: MaskKind) {
    let faces = [&NOSE_OUT_FACE];
    let mut harness = Setup {
        landmarks: script(|_| LandmarkStep::Absent),
        settings: hold_of(kind),
        ..real_gate_setup(&faces, |_| 0)
    }
    .start();
    harness.next();
    for n in 1..=REAL_LAST {
        let sent = harness.send(n, time_of(n));
        assert!(!is_neutral(&sent), "{kind:?}, frame {n}");
        assert!(
            covered(&sent, n, NOSE_OUT_FACE.rect),
            "{kind:?}, frame {n}: {sent:?}"
        );
        assert_eq!(
            harness.cover.draws(n),
            [RegionDraw::Blur],
            "{kind:?}, frame {n}"
        );
    }
    assert_eq!(harness.gate.total(), 0, "{kind:?}");
}

/// The landmark run on the face the nose test would refuse fails, then
/// hangs: the neutral frame at once, then at the output limit, with the
/// composed gate never asked (the composition leaves this path alone).
/// Under each mask kind.
#[test]
fn nose_test_sends_neutral_frame_when_model_errors_or_times_out() {
    for kind in [MaskKind::Dental, MaskKind::ThreePanel] {
        nose_test_sends_neutral_frame_when_model_errors_or_times_out_under(kind);
    }
}

fn nose_test_sends_neutral_frame_when_model_errors_or_times_out_under(kind: MaskKind) {
    // As `mask_hold_sends_neutral_frame_when_landmarks_error_or_time_out`:
    // frame 5 is delivered while the detector holds frame 4, so no capture
    // timeout comes between them.
    let (_, track) = NOSE_OUT_FACE.generate();
    let (step, rect) = (detected(&track), NOSE_OUT_FACE.rect);
    let faces = [&NOSE_OUT_FACE];
    let mut harness = Setup {
        detect: script(move |n| {
            if n == FIRST_RUN {
                Step::Hold([Some(rect), None])
            } else {
                step
            }
        }),
        landmarks: script(|n| match n {
            FIRST_RUN => LandmarkStep::Fail(POSE_RETRY),
            5 => LandmarkStep::Hold,
            _ => LandmarkStep::Generated(0),
        }),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        settings: hold_of(kind),
        ..real_gate_setup(&faces, |_| 0)
    }
    .start();
    for n in 1..FIRST_RUN {
        let sent = sent_frame(&mut harness, n, time_of(n));
        assert!(covered(&sent, n, rect), "{kind:?}, frame {n}");
    }
    harness.skip_sent();
    harness.deliver(FIRST_RUN, time_of(FIRST_RUN));
    harness.detector.wait_held(1);
    harness.deliver(5, time_of(5));
    harness.detector.release();
    let sent = next_policy_neutral(&mut harness);
    assert!(is_neutral(&sent), "{sent:?}");
    harness.landmarker.wait_held(1);
    harness.skip_sent();
    for _ in 0..2 {
        let sent = harness.next();
        assert!(is_neutral(&sent), "{sent:?}");
        assert_eq!(frame_number(&sent.bytes), None);
    }
    assert_eq!(harness.gate.total(), 0);
}

/// The face of frame `n` in the test below: the ready face up to its
/// first landmark run, the keep-only face after.
fn ready_then_keep_only(n: u32) -> usize {
    usize::from(n > FIRST_RUN)
}

/// The gate answers keep-only from the first frame after the change, with
/// no settling frame: the detector's eye distance, which changes at once
/// (21 to 17 px, whole pixels), alone puts the face under the start floor
/// while the landmarks pass the follower's smoothing, and the five-point
/// error stays inside the keep bound meanwhile.
///
/// On the frames between the two faces the landmarks are the follower's
/// smoothed points, which belong to neither generated face, so the product
/// gate's nose-and-mouth test runs there on points whose distance from the
/// mask's edge this test does not assert (only the two end faces are
/// checked: their verdicts in `GeneratedFace::generate`, their margins in
/// the gate's unit tests). A change of the mask's mesh could therefore show
/// here first.
#[test]
fn the_real_gate_keeps_a_mask_through_frames_that_could_not_start_one() {
    const LAST: u32 = 12;
    let faces = [&READY_FACE, &KEEP_ONLY_FACE];
    let mut harness = real_gate_setup(&faces, ready_then_keep_only).start();
    sent_masked_from_the_first_run(&mut harness, &faces, ready_then_keep_only, LAST);
    let verdicts = verdicts_through(&harness, LAST);
    let mut want = vec![Verdict::NotAsked; FIRST_RUN as usize - 1];
    want.push(Verdict::ReadyToStart);
    want.resize(LAST as usize, Verdict::KeepOnly);
    assert_eq!(verdicts, want);
    let track = harness.cover.first_track(FIRST_RUN);
    assert!(track.is_some());
    for n in FIRST_RUN..=LAST {
        let masked = [RegionDraw::Mask(Slot::First)];
        assert_eq!(harness.cover.draws(n), masked, "frame {n}: {verdicts:?}");
        assert_eq!(harness.cover.first_track(n), track, "frame {n}");
        assert!(!harness.cover.stand_requested(n), "frame {n}");
    }
}

// The trusted face's pose in the loop: the plan carries it from the
// inference thread, the real cover (built with the dental shape under the
// hold, as the product's factory builds it) draws the mask by it, and the
// cover is told to forget what it keeps of a pose whenever a frame leaves
// the loop neutral. Counts of those calls are asserted to rise or to stay,
// never as an exact number.

/// The ready face's loop under the real gate, up to frame [`FIRST_RUN`]
/// sent, that frame asserted masked with the cover's blur flag false.
fn masked_through_the_first_run(setup: Setup) -> Harness {
    let track = READY_FACE.generate().1;
    let mut harness = setup.start();
    harness.next();
    for n in 1..=FIRST_RUN {
        let sent = harness.send(n, time_of(n));
        if n == FIRST_RUN {
            assert!(masked(&sent, n, &track), "premise: masked: {sent:?}");
        }
    }
    let status = status_of_frame(&harness, FIRST_RUN);
    assert!(
        !status.published_mask_blurred,
        "premise: the mask was drawn"
    );
    harness
}

fn ready_face_setup() -> Setup {
    real_gate_setup(&[&READY_FACE], |_| 0)
}

/// A pair far older than the hold bound when taken is sent neutral by the
/// loop itself, without reaching the cover: only the neutral send's own
/// call can make the cover forget.
#[test]
fn a_neutral_send_makes_the_cover_forget_its_poses() {
    let mut harness = masked_through_the_first_run(ready_face_setup());
    let before = harness.cover.forgets();
    let n = FIRST_RUN + 1;
    harness.set_clock(time_of(n) + 120_000);
    harness.deliver_ahead_of_clock(n, time_of(n), size());
    assert!(is_neutral(&harness.next()));
    let status = status_of_frame(&harness, n);
    let cause = status.neutral_cause;
    assert_eq!(cause, Some(NeutralCause::TooOldAtHoldBound), "premise");
    assert!(harness.cover.forgets() > before);
}

/// A capture error after a masked frame. What rules out the loop's own
/// neutral send as the path are the two premises asserted first: the frame
/// before was published covered (so no start-up neutral is owed) and no
/// output error stands (so no neutral is owed after a send error); the
/// error's pair therefore reaches the composition, and only the call after
/// it can make the cover forget. The cause asserted afterwards does not
/// tell the two paths apart (`send_neutral` names a capture error's pair by
/// the capture's cause too); it only checks that the frame is the error's.
#[test]
fn a_failed_capture_makes_the_cover_forget_its_poses() {
    let mut harness = masked_through_the_first_run(ready_face_setup());
    let status = harness.status_now();
    assert_eq!(status.published, Some(PolicyOutput::Covered), "premise");
    assert_eq!(status.output, None, "premise: no send error is owed");
    let before = harness.cover.forgets();
    harness.fail(NOT_FOUND);
    assert!(is_neutral(&harness.next()));
    let status = status_of_frame(&harness, FIRST_RUN + 1);
    let cause = status.neutral_cause;
    assert_eq!(cause, Some(NeutralCause::CaptureError), "premise");
    assert!(harness.cover.forgets() > before);
}

/// The first frame of a new capture generation, with no face, is planned
/// neutral; read just before and just after it, with no capture error and
/// no neutral the loop sends itself in between, the count rises.
#[test]
fn a_new_generation_planned_neutral_makes_the_cover_forget() {
    let step = detected(&READY_FACE.generate().1);
    let other_device = FrameSize::new(WIDTH, HEIGHT + 4).unwrap();
    let mut harness = masked_through_the_first_run(Setup {
        detect: script(move |n| if n <= FIRST_RUN { step } else { NOTHING }),
        ..ready_face_setup()
    });
    let before = harness.cover.forgets();
    let n = FIRST_RUN + 1;
    harness.deliver_from(n, time_of(n), other_device);
    let sent = harness.next();
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.fallback, Some(Fallback::NeutralPolicy), "premise");
    let status = status_of_frame(&harness, n);
    assert_eq!(
        status.neutral_cause, None,
        "premise: not a neutral of its own"
    );
    assert!(harness.cover.forgets() > before);
}

/// A cover error on the frame after a masked one: `compose` seals it
/// neutral, and the call after the composition makes the cover forget.
#[test]
fn a_frame_composed_neutral_makes_the_cover_forget() {
    let failing = FIRST_RUN + 1;
    let mut harness = masked_through_the_first_run(Setup {
        cover: script(move |n| {
            if n == failing {
                CoverStep::CopyThenFail(DRAW_FAILED)
            } else {
                CoverStep::Draw
            }
        }),
        ..ready_face_setup()
    });
    let before = harness.cover.forgets();
    let sent = harness.send(failing, time_of(failing));
    assert!(is_neutral(&sent), "{sent:?}");
    let fallback = sent.fallback;
    assert_eq!(
        fallback,
        Some(Fallback::CoverFailed(DRAW_FAILED)),
        "premise"
    );
    status_of_frame(&harness, failing);
    assert!(harness.cover.forgets() > before);
}

/// Frames drawn with the mask are not a reason to forget: the count stays
/// across them.
#[test]
fn covered_pairs_make_the_cover_forget_nothing() {
    let track = READY_FACE.generate().1;
    let mut harness = masked_through_the_first_run(ready_face_setup());
    let before = harness.cover.forgets();
    for n in FIRST_RUN + 1..=REAL_LAST {
        let sent = harness.send(n, time_of(n));
        assert!(masked(&sent, n, &track), "frame {n}: {sent:?}");
        status_of_frame(&harness, n);
    }
    assert_eq!(harness.cover.forgets(), before);
}

/// A pair taken later than the output limit but inside the hold bound is
/// still drawn with a pose: the face is masked and the cover did not blur
/// it. The face does not move, so this does not tell its own pose from an
/// earlier frame's; what ties a pose to its own frame is core's stamp
/// check (`CoverInput::mask_pose` gives a pose only for the plan's own
/// frame; core's `cover_input_gives_no_pose_for_another_frame`).
#[test]
fn a_late_pair_is_still_drawn_with_a_pose() {
    let track = READY_FACE.generate().1;
    let late = FIRST_RUN + 1;
    let Step::Detected(found) = detected(&track) else {
        panic!("a detection step");
    };
    let mut harness = masked_through_the_first_run(Setup {
        detect: script(move |n| {
            if n == late {
                Step::HoldDetected(found)
            } else {
                Step::Detected(found)
            }
        }),
        limits: PATIENT,
        frame_wait: FrameWait::Quiet,
        ..ready_face_setup()
    });
    harness.deliver(late, time_of(late));
    harness.detector.wait_held(1);
    // Between the output limit (900 ms) and the bound (1 s).
    harness.set_clock(time_of(late) + 950);
    harness.detector.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(late));
    assert!(masked(&sent, late, &track), "{sent:?}");
    let status = harness.wait_status(|status| status.timing.sent_late >= 1);
    assert_eq!(status.late, 1, "premise: taken late");
    assert!(!status.published_mask_blurred);
}

/// A plan whose regions are all `Mask` (so only the cover's report can give
/// the blur hint), drawn by a cover that says it blurred a mask: the
/// window's picture says blurred.
#[test]
fn the_hint_says_blurred_when_the_cover_blurred_a_mask() {
    let mut harness = Setup {
        cover: script(|n| {
            if n >= FIRST_RUN {
                CoverStep::BlursMask
            } else {
                CoverStep::Draw
            }
        }),
        preview: Preview::On,
        ..ready_face_setup()
    }
    .start();
    hinted_start(&mut harness);
    for n in 1..=REAL_LAST {
        let (sent, hint) = send_hinted(&mut harness, n, time_of(n));
        assert!(!is_neutral(&sent), "frame {n}");
        if n >= FIRST_RUN {
            let draws = harness.cover.draws(n);
            assert_eq!(draws, [RegionDraw::Mask(Slot::First)], "frame {n}: premise");
            assert_eq!(hint, MaskHint::Blurred, "frame {n}");
        }
    }
}

/// A gate (a fake one; the product's needs the pose) that says ready on
/// points no pose fits: the `Mask` region is planned without a pose. On
/// the hold's first mask (frame [`FIRST_RUN`]) the cover blurs the whole
/// face and reports the blur; after it (ADR-0004's amendment of
/// 2026-12-21) the cover leaves the face as the frame is and reports it
/// unmasked, and the window's picture says so. First, so that a cover with
/// no shape cannot pass it, the harness's cover is shown to mask a face
/// that has a pose.
#[test]
fn a_mask_region_without_a_pose_is_blurred_before_the_first_mask_and_shown_after_it() {
    drop(masked_through_the_first_run(ready_face_setup()));
    let mut harness = mask_hold(Setup {
        verdicts: script(|_| [GateStep::Ready; 2]),
        ..previewed()
    });
    hinted_start(&mut harness);
    let whole = (face_a().width * face_a().height) as usize;
    for n in 1..=REAL_LAST {
        let (sent, hint) = send_hinted(&mut harness, n, time_of(n));
        let status = status_of_frame(&harness, n);
        if n < FIRST_RUN {
            assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
            continue;
        }
        assert_eq!(harness.gate.verdict(n), Verdict::ReadyToStart, "premise");
        let draws = harness.cover.draws(n);
        assert_eq!(draws, [RegionDraw::Mask(Slot::First)], "frame {n}: premise");
        if n == FIRST_RUN {
            assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
            assert!(status.published_mask_blurred, "frame {n}: not reported");
            assert!(!status.published_unmasked, "frame {n}");
            assert_eq!(hint, MaskHint::Blurred, "frame {n}");
        } else {
            assert_eq!((sent.policy, sent.fallback), (PolicyOutput::Covered, None));
            assert_eq!(bare_pixels(&sent, n, face_a()), whole, "frame {n}");
            assert!(status.published_unmasked, "frame {n}: not reported");
            assert!(!status.published_mask_blurred, "frame {n}");
            assert_eq!(hint, MaskHint::Unmasked, "frame {n}");
        }
    }
}

/// The ready face in frames of one colour, `value` in every byte but the
/// frame number's: the sent pixels at the detector's nose and mouth
/// corners of frames [`FIRST_RUN`] to [`REAL_LAST`], each frame's blur
/// flag asserted false.
fn trusted_pixels_over(value: u8) -> Vec<[u8; 4]> {
    let track = READY_FACE.generate().1;
    let mut harness = ready_face_setup().start();
    harness.next();
    let mut pixels = Vec::new();
    for n in 1..=REAL_LAST {
        harness.deliver_solid(n, time_of(n), value);
        let sent = harness.next();
        if n >= FIRST_RUN {
            assert_eq!(harness.cover.draws(n), [RegionDraw::Mask(Slot::First)]);
            let flag = status_of_frame(&harness, n).published_mask_blurred;
            assert!(!flag, "frame {n} over {value}");
            let points = trusted_points(&track);
            pixels.extend(points.map(|point| pixel_at(&sent, point)));
        }
    }
    pixels
}

/// The product's gate passed the face, so the mask placed by the same pose
/// covers the detector's nose and mouth corners: under an all-black and an
/// all-white camera the sent pixels there are equal (no camera byte shows
/// through; a blur, or a mask that missed them, would differ).
#[test]
fn the_sent_frame_covers_every_point_the_product_gate_passed() {
    let black = trusted_pixels_over(0x00);
    let white = trusted_pixels_over(0xFF);
    assert_eq!(black.len(), 3 * (REAL_LAST - FIRST_RUN + 1) as usize);
    assert!(black == white, "a camera byte shows at a trusted point");
}

/// What a `FrameCover` built as the product's factory builds it for
/// `render` draws for frame `n` of the harness's camera, under a `Covered`
/// plan with one `Mask(First)` region `rect` of `track`, `pose` and the
/// mask light `light`.
fn drawn_alone(
    n: u32,
    render: RenderSettings,
    region: (garim_core::PixelRect, garim_core::TrackId),
    pose: garim_core::FacePose,
    light: f32,
) -> Vec<u8> {
    use garim_core::test_support::{
        fake_plan, fixed_generation, region_drawn, set_mask_light, set_mask_pose,
    };
    use garim_core::{FrameBuffer, OutputLoan, PixelFormat, compose};
    let mut camera = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let mut view = camera.frame_mut();
    let (bytes, stride) = view.plane_mut();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let at = y as usize * stride + 4 * x as usize;
            bytes[at..at + 4].copy_from_slice(&camera_pixel(n, x, y));
        }
    }
    let frame = camera.frame(fixed_generation(1), 0, at(time_of(n)));
    let draw = RegionDraw::Mask(Slot::First);
    let region = region_drawn(region.0, Some(region.1), None, draw).unwrap();
    let mut plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
    set_mask_pose(&mut plan, Slot::First, pose);
    set_mask_light(&mut plan, light);
    let mut cover = real_cover_of(size(), render).unwrap();
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let mut view = out.frame_mut();
    let sealed = compose(
        frame,
        &plan,
        &PolicyConfig::default(),
        &mut cover,
        OutputLoan::new(view.reborrow()),
    );
    assert!(
        !sealed.blurred_instead_of_mask(),
        "premise: drawn alone masked"
    );
    view.plane_mut().0.to_vec()
}

/// The frame the loop sent with the ready face masked is, byte for byte,
/// what a cover built the same way draws for the same camera frame: the
/// right pose, frame size and shape at once. Independent of the loop: the
/// pose (`face_pose` of the generated points), the shape
/// (`MaskShape::dental`), the frame size, the camera frame and the cover's
/// construction (`real_cover_of`). Taken from the loop: the region's
/// rectangle, its track and the mask light's value, as the cover was handed
/// them. Whether that value is right is not this test's to prove (that is
/// `garim-core`'s `policy/light.rs` and the two sign tests of
/// `pipeline/inference.rs`); what it proves of the light is that the value
/// in the plan is the one the output thread drew with. Bytes 0..4 (the
/// top-left pixel, the harness's frame-number mark) are excluded. And the
/// same face refused by the gate is sent with no camera pixel in its box.
#[test]
fn a_masked_face_is_sent_exactly_as_the_cover_draws_it_for_that_pose() {
    let (points, track) = READY_FACE.generate();
    let pose = garim_vision::face_pose(&points, size()).unwrap();
    let mut harness = masked_through_the_first_run(ready_face_setup());
    let n = FIRST_RUN + 1;
    let sent = harness.send(n, time_of(n));
    assert!(masked(&sent, n, &track), "premise: {sent:?}");
    let rect = harness.cover.first_rect(n).expect("premise: a region");
    let id = harness.cover.first_track(n).expect("premise: a track");
    let light = harness.cover.mask_light(n);
    assert!(
        light.is_finite() && light != 0.0 && light.abs() <= garim_core::MASK_LIGHT_X_MAX,
        "premise: the plan carries a light value: {light}"
    );
    let render = mask_hold_settings().render;
    let region = (rect, garim_core::TrackId(id));
    let alone = drawn_alone(n, render, region, pose, light);
    assert_eq!(sent.bytes.len(), alone.len());
    let differing = (4..sent.bytes.len())
        .filter(|&i| sent.bytes[i] != alone[i])
        .count();
    assert_eq!(
        differing, 0,
        "bytes that differ from the cover's own drawing"
    );

    let mut refused = Setup {
        verdicts: script(|_| [GateStep::NotReady; 2]),
        ..ready_face_setup()
    }
    .start();
    refused.next();
    for n in 1..=REAL_LAST {
        let sent = refused.send(n, time_of(n));
        assert!(
            covered(&sent, n, READY_FACE.rect),
            "refused, frame {n}: {sent:?}"
        );
    }
}

/// Holds the cover on frame `k - 1`, lets frame `k` be planned under the
/// harness's settings (masked, with its pose), then switches the settings
/// to `then` before frame `k` is drawn; frame `k` as sent and its hint.
fn drawn_after_a_switch(then: Settings) -> (Sent, MaskHint, Status) {
    let k = FIRST_RUN + 2;
    let mut harness = Setup {
        cover: script(move |n| {
            if n == k - 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        preview: Preview::On,
        ..ready_face_setup()
    }
    .start();
    hinted_start(&mut harness);
    for n in 1..k - 1 {
        send_hinted(&mut harness, n, time_of(n));
    }
    harness.deliver(k - 1, time_of(k - 1));
    harness.cover.wait_held(1);
    harness.deliver(k, time_of(k));
    // The landmark run of frame `k` begins after its settings were read.
    harness.landmarker.wait_frame(k);
    harness.pipeline().set_settings(then);
    harness.cover.release();
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(k));
    let status = status_of_frame(&harness, k);
    assert_eq!(harness.gate.verdict(k), Verdict::ReadyToStart, "premise");
    let draws = harness.cover.draws(k);
    assert_eq!(
        draws,
        [RegionDraw::Mask(Slot::First)],
        "premise: planned masked"
    );
    (sent, taken_hint(&mut harness), status)
}

/// With the hold switched off between the plan and the draw, the cover
/// built for the new settings has no shape and draws the style's own cover
/// over the whole box: no mask, no blur reported, no blur hint, and not
/// the neutral frame.
#[test]
fn a_pair_planned_under_the_hold_and_drawn_after_it_is_switched_off_shows_the_styles_cover() {
    let mut off = mask_hold_settings();
    off.render.mask_hold = false;
    let (sent, hint, status) = drawn_after_a_switch(off);
    let k = FIRST_RUN + 2;
    assert!(covered(&sent, k, READY_FACE.rect), "{sent:?}");
    assert!(!status.published_mask_blurred);
    assert_eq!(hint, MaskHint::NoBlur);
}

/// As above with the style changed and the hold left on.
#[test]
fn a_pair_planned_under_the_mask_style_and_drawn_under_another_shows_that_styles_cover() {
    let mut mosaic = mask_hold_settings();
    mosaic.render.style = garim_core::CoverStyle::Mosaic;
    let (sent, hint, status) = drawn_after_a_switch(mosaic);
    let k = FIRST_RUN + 2;
    assert!(covered(&sent, k, READY_FACE.rect), "{sent:?}");
    assert!(!status.published_mask_blurred);
    assert_eq!(hint, MaskHint::NoBlur);
}

/// Counts `forget_mask_poses` and draws nothing.
struct CountsForgets(Arc<std::sync::atomic::AtomicU64>);

impl Cover for CountsForgets {
    fn cover(&mut self, _: &CoverInput<'_>, _: FrameMut<'_>) -> Result<(), StageError> {
        Ok(())
    }

    fn forget_mask_poses(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// The harness's wrappers pass `forget_mask_poses` on to the cover they
/// wrap, so the loop's call reaches the real cover in every test.
#[test]
fn the_wrappers_forward_forget_mask_poses() {
    let count = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut scripted = ScriptedCover::over(CountsForgets(Arc::clone(&count)));
    scripted.forget_mask_poses();
    assert_eq!(count.load(Ordering::SeqCst), 1, "ScriptedCover");
    assert_eq!(scripted.probe().forgets(), 1);
    let mut panics = WritesThenPanics {
        inner: CountsForgets(Arc::clone(&count)),
        on: 0,
    };
    panics.forget_mask_poses();
    assert_eq!(count.load(Ordering::SeqCst), 2, "WritesThenPanics");
}

// The two mandatory failure modes of the landmark stage while the ready
// face is actually drawn masked (its pose fitted, the shape in the cover),
// not on points no pose fits.

/// Frame `n` as sent, classified by what its plan drew: a frame whose plan
/// drew the face `Mask` must show it masked (`masked`) with the cover's
/// blur flag false; any other frame must leave no camera pixel in the
/// face's box (`covered`). So no blurred frame passes as `masked`. `flag`
/// is frame `n`'s own blur flag, read exactly by the caller. Returns
/// whether the frame was drawn `Mask`.
fn masked_or_covered(
    harness: &Harness,
    (sent, n, flag): (&Sent, u32, bool),
    track: &garim_core::FaceTrack,
) -> bool {
    let drawn_mask = harness.cover.draws(n) == [RegionDraw::Mask(Slot::First)];
    if drawn_mask {
        assert!(masked(sent, n, track), "frame {n}: drawn Mask: {sent:?}");
        assert!(!flag, "frame {n}: the cover blurred the mask");
    } else {
        assert!(covered(sent, n, READY_FACE.rect), "frame {n}: {sent:?}");
    }
    drawn_mask
}

/// The sends observed so far that were new frames, not sent again.
fn new_sends_observed(harness: &Harness) -> u64 {
    let observer = &harness.observer;
    let new = (0..observer.sent()).filter(|&i| !observer.was_resent(i).expect("a kept record"));
    new.count() as u64
}

/// The cover's blur flag of the last new frame observed, from the status
/// copy that has counted exactly the new frames observed so far (a frame
/// sent again leaves the flag as it was). Exact only while no new frame
/// can be sent unobserved: the caller holds the inference thread in the
/// detector on the next frame (so no capture timeout fires) and the last
/// frame is held for sending again (so no neutral frame comes by the
/// limit); the equality is asserted, never assumed.
fn flag_of_the_last_new_frame(harness: &Harness) -> bool {
    let new = new_sends_observed(harness);
    let status = harness.wait_status(|status| status.sent - status.timing.resent >= new);
    let counted = status.sent - status.timing.resent;
    assert_eq!(counted, new, "a new frame was sent unobserved");
    status.published_mask_blurred
}

/// After frames sent masked, a landmark run that fails sends that frame
/// neutral at once and makes the cover forget; every later frame with
/// landmarks is masked (drawn `Mask`, flag false) or covered. The second
/// case, a run that hangs, is [`landmark_run_hangs_while_masked`].
#[test]
fn a_landmark_error_while_masked_sends_neutral_at_once() {
    landmark_run_fails_while_masked();
    landmark_run_hangs_while_masked();
}

fn landmark_run_fails_while_masked() {
    let track = READY_FACE.generate().1;
    let failing = FIRST_RUN + 1;
    let mut harness = masked_through_the_first_run(Setup {
        landmarks: script(move |n| {
            if n == failing {
                LandmarkStep::Fail(POSE_RETRY)
            } else {
                LandmarkStep::Generated(0)
            }
        }),
        ..ready_face_setup()
    });
    let before = harness.cover.forgets();
    let sent = harness.send(failing, time_of(failing));
    assert!(is_neutral(&sent), "the failed run's frame: {sent:?}");
    status_of_frame(&harness, failing);
    assert!(harness.cover.forgets() > before, "the cover did not forget");
    let mut masked_again = false;
    for n in failing + 1..=failing + 8 {
        let sent = harness.send(n, time_of(n));
        // Exact: `status_of_frame` asserts the copy counted this frame and
        // none after it (the paced limits send nothing by themselves).
        let flag = status_of_frame(&harness, n).published_mask_blurred;
        masked_again |= masked_or_covered(&harness, (&sent, n, flag), &track);
    }
    assert!(masked_again, "the face is never masked again");
}

/// After frames sent masked, a landmark run that hangs: no new plan comes,
/// so the loop may send the last masked frame again while it is inside the
/// bound by capture time (ADR-0004's amendment of 2026-12-03); once that
/// frame is past the bound the loop sends the neutral frame and the cover
/// forgets. When the run returns, the frames after it are masked (drawn
/// `Mask`, flag false) or covered, at least one of them masked again, and
/// every frame sent between is neutral or the last frame sent again. The
/// frames the loop sends again before the bound are passed over and not
/// checked here (the existing hold tests cover them).
///
/// After the release each frame waits in the detector until the next one
/// is delivered, so the inference thread is never idle long enough for a
/// capture timeout, and each frame's own blur flag is read exactly
/// ([`flag_of_the_last_new_frame`]) with no sleep.
fn landmark_run_hangs_while_masked() {
    let track = READY_FACE.generate().1;
    let hung = FIRST_RUN + 1;
    let Step::Detected(found) = detected(&track) else {
        panic!("a detection step");
    };
    let mut harness = masked_through_the_first_run(Setup {
        detect: script(move |n| {
            if n > hung {
                Step::HoldDetected(found)
            } else {
                Step::Detected(found)
            }
        }),
        landmarks: script(move |n| {
            if n == hung {
                LandmarkStep::Hold
            } else {
                LandmarkStep::Generated(0)
            }
        }),
        limits: PATIENT,
        ..ready_face_setup()
    });
    let before = harness.cover.forgets();
    harness.deliver(hung, time_of(hung));
    harness.landmarker.wait_held(1);
    // Past the hold bound (1 s) of the last frame sent, by capture time.
    let later = time_of(FIRST_RUN) + 1_100;
    harness.set_clock(later);
    let sent = harness.next_matching(|sent| sent.policy == PolicyOutput::Neutral);
    assert!(is_neutral(&sent), "{sent:?}");
    let status = harness.wait_status(|status| status.neutral_cause.is_some());
    assert_eq!(
        status.neutral_cause,
        Some(NeutralCause::HoldEnded),
        "premise"
    );
    assert!(harness.cover.forgets() > before, "the cover did not forget");
    // The hung frame's own pair is older than its limit when it comes (it
    // goes out neutral). The next frame waits in the mailbox meanwhile and
    // then in the detector.
    let at = |n: u32| later + 100 * u64::from(n - hung);
    harness.deliver(hung + 1, at(hung + 1));
    harness.landmarker.release();
    harness.detector.wait_held(1);
    let mut masked_again = false;
    for (k, n) in (hung + 1..=hung + 8).enumerate() {
        harness.deliver(n + 1, at(n + 1));
        harness.detector.release();
        harness.detector.wait_held(k as u64 + 2);
        let sent = loop {
            let (sent, resent) = harness.next_resent();
            if !resent && frame_number(&sent.bytes) == Some(n) {
                break sent;
            }
            assert!(resent || is_neutral(&sent), "before frame {n}: {sent:?}");
        };
        let flag = flag_of_the_last_new_frame(&harness);
        masked_again |= masked_or_covered(&harness, (&sent, n, flag), &track);
    }
    assert!(masked_again, "the face is never masked again");
}

/// After frames sent masked, the landmark model finds nothing on the face:
/// each frame either stands on a kept frame of this run (the status says it
/// stood) or leaves no camera pixel in the face's box; none is neutral and
/// none is drawn `Mask`.
#[test]
fn landmarks_absent_while_masked_follow_the_cover_policy() {
    let mut harness = masked_through_the_first_run(Setup {
        landmarks: script(|n| {
            if n <= FIRST_RUN {
                LandmarkStep::Generated(0)
            } else {
                LandmarkStep::Absent
            }
        }),
        ..ready_face_setup()
    });
    // Whether the policy stands here is its own rule; standing and covering
    // are both what the cover policy allows, so neither is required.
    for n in FIRST_RUN + 1..=REAL_LAST + 4 {
        let sent = harness.send(n, time_of(n));
        let status = status_of_frame(&harness, n);
        assert!(!is_neutral(&sent), "frame {n}: {sent:?}");
        let draws = harness.cover.draws(n);
        assert!(
            !draws.contains(&RegionDraw::Mask(Slot::First)),
            "frame {n}: drawn Mask: {draws:?}"
        );
        if status.published_stood {
            // The kept frame is one this run drew and sent before.
            let kept = frame_number(&sent.bytes);
            assert!(
                kept.is_some_and(|k| (FIRST_RUN..n).contains(&k)),
                "frame {n}: {kept:?}"
            );
        } else {
            assert!(covered(&sent, n, READY_FACE.rect), "frame {n}: {sent:?}");
        }
    }
}

/// After the hold's first mask (ADR-0004's amendment of 2026-12-21), a face
/// the landmark model no longer finds (turned away): the picture stands on
/// a masked frame for the stand's bound, then the face is sent as the frame
/// is, not blurred, and the window's picture says it is unmasked.
#[test]
fn after_the_first_mask_a_face_turned_away_is_unmasked_not_blurred() {
    let mut harness = masked_through_the_first_run(Setup {
        landmarks: script(|n| {
            if n <= FIRST_RUN {
                LandmarkStep::Generated(0)
            } else {
                LandmarkStep::Absent
            }
        }),
        preview: Preview::On,
        ..ready_face_setup()
    });
    let area = READY_FACE.rect;
    let whole = (area.width * area.height) as usize;
    let mut live = Vec::new();
    for n in FIRST_RUN + 1..=FIRST_RUN + 200 {
        let (sent, hint) = send_hinted(&mut harness, n, time_of(n));
        assert!(!is_neutral(&sent), "frame {n}: {sent:?}");
        if status_of_frame(&harness, n).published_stood {
            assert!(live.is_empty(), "stood at {n} after a live frame");
            continue;
        }
        assert_eq!(sent.policy, PolicyOutput::Covered, "frame {n}");
        assert_eq!(bare_pixels(&sent, n, area), whole, "frame {n}: drawn over");
        assert_eq!(hint, MaskHint::Unmasked, "frame {n}");
        live.push(n);
        if live.len() == 3 {
            break;
        }
    }
    assert_eq!(live.len(), 3, "the stand never ended: {live:?}");
}

// Every Neutral cause drops the hold and with it its first mask (ADR-0004's
// amendment of 2026-12-21): after it the ready face is blurred again, never
// shown as the frame, until a mask is placed anew.

/// The ready face's gate: the product's, except not ready on frames
/// `FIRST_RUN + 1` to `FIRST_RUN + 4`, so a cause there is followed by
/// frames with no mask.
fn not_ready_after_the_first_run(n: u32) -> [GateStep; 2] {
    if (FIRST_RUN + 1..=FIRST_RUN + 4).contains(&n) {
        [GateStep::NotReady; 2]
    } else {
        [GateStep::Real; 2]
    }
}

/// From frame `from`, sends the ready face until its plan draws it `Mask`
/// again (the hold's next first mask), at most 20 frames. Each frame
/// before it is neutral or covered (blurred, no camera pixel), and none is
/// reported unmasked; that frame shows the face masked and is not reported
/// unmasked either. Returns the number of blurred frames before it.
fn blurred_until_the_next_first_mask(harness: &mut Harness, from: u32) -> usize {
    let track = READY_FACE.generate().1;
    let mut blurred = 0;
    for n in from..from + 20 {
        let sent = harness.send(n, time_of(n));
        // The status counts a frame only after the fake camera has it; `>=`
        // because a resend may count one more meanwhile.
        let seen = harness.observer.sent();
        let status = harness.wait_status(|status| status.sent >= seen);
        assert!(!status.published_unmasked, "frame {n}: reported unmasked");
        if is_neutral(&sent) {
            continue;
        }
        if harness
            .cover
            .draws(n)
            .contains(&RegionDraw::Mask(Slot::First))
        {
            assert!(masked(&sent, n, &track), "frame {n}: the mask not drawn");
            return blurred;
        }
        assert!(covered(&sent, n, READY_FACE.rect), "frame {n}: {sent:?}");
        blurred += 1;
    }
    panic!("no mask within 20 frames of frame {from}");
}

#[test]
fn after_a_landmark_error_the_face_is_blurred_until_the_next_first_mask() {
    let mut harness = masked_through_the_first_run(Setup {
        landmarks: script(|n| {
            if n == FIRST_RUN + 1 {
                LandmarkStep::Fail(POSE_RETRY)
            } else {
                LandmarkStep::Generated(0)
            }
        }),
        verdicts: script(not_ready_after_the_first_run),
        ..ready_face_setup()
    });
    let error = harness.send(FIRST_RUN + 1, time_of(FIRST_RUN + 1));
    assert!(is_neutral(&error), "{error:?}");
    let blurred = blurred_until_the_next_first_mask(&mut harness, FIRST_RUN + 2);
    assert!(blurred > 0, "premise: no frame without a mask");
}

/// The outcome only. The harness's timeout is the one a backend's reopen
/// posts (`Harness::fail` → `Publisher::fail`, which ends the capture
/// generation), so the hold is dropped twice: by `capture_silence`
/// (`inference.rs`, the timeout arm of `plan_next`) and, on the next frame,
/// by the new generation's clear in `CoverPolicy::guard`; no single fault
/// leaves the bit set here. Each mechanism is pinned in `garim-core`:
/// `capture_silence_drops_the_first_mask_bit` and
/// `a_new_generation_drops_the_first_mask_bit`.
#[test]
fn after_a_capture_timeout_the_face_is_blurred_until_the_next_first_mask() {
    let mut harness = masked_through_the_first_run(Setup {
        verdicts: script(not_ready_after_the_first_run),
        ..ready_face_setup()
    });
    harness.fail(TIMEOUT);
    assert!(is_neutral(&harness.next()));
    let blurred = blurred_until_the_next_first_mask(&mut harness, FIRST_RUN + 1);
    assert!(blurred > 0, "premise: no frame without a mask");
}

// One mask kind per frame (ADR-0025, amendment of 2026-12-13): the gate
// tests the kind of the settings a frame is planned under, and the output
// draws that pair with a cover of the same kind, whatever kind is current
// when it is drawn; every other render field is the current one. The probe:
// the scripted cover's factory records each build's kind
// (`Probe::built_kinds`) and, with `Setup::stamp_kind`, each cover stamps
// its kind on every frame it draws (`stamped_kind`).

/// The hold's settings with the mask shape `kind`.
fn hold_of(kind: MaskKind) -> Settings {
    let mut settings = mask_hold_settings();
    settings.render.mask_kind = kind;
    settings
}

/// The ready face under the hold and `kind`, every cover stamping its
/// kind. The gate is scripted to answer ready under every kind, so the
/// shape decides nothing at the gate and only the drawing is tested; the
/// cover waits on frame `held` until released.
fn kind_race_setup(kind: MaskKind, held: u32) -> Setup {
    Setup {
        verdicts: script(|_| [GateStep::Ready; 2]),
        settings: hold_of(kind),
        stamp_kind: true,
        cover: script(move |n| {
            if n == held {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        limits: PATIENT,
        frame_wait: FrameWait::Quiet,
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
}

/// Asserts that `sent` is frame `n` with `track`'s face masked by a cover
/// of `kind`, and (from the status, once it has counted the frame) that
/// the cover did not blur the mask.
fn masked_by(
    harness: &Harness,
    sent: &Sent,
    n: u32,
    track: &garim_core::FaceTrack,
    kind: MaskKind,
) {
    assert!(masked(sent, n, track), "frame {n}: {sent:?}");
    assert_eq!(stamped_kind(sent), Some(kind), "frame {n}");
    let count = harness.observer.sent();
    let status = harness.wait_status(|status| status.sent >= count);
    assert!(
        !status.published_mask_blurred,
        "frame {n}: the cover blurred the mask"
    );
}

/// Every frame sent from here up to and including the first that carries
/// frame `n`'s number, none of them neutral.
fn sent_through(harness: &mut Harness, n: u32) -> Vec<Sent> {
    let mut sent = Vec::new();
    for _ in 0..40 {
        let next = harness.next();
        assert!(!is_neutral(&next), "a neutral frame before frame {n}");
        let done = frame_number(&next.bytes) == Some(n);
        sent.push(next);
        if done {
            return sent;
        }
    }
    panic!("frame {n} was not sent");
}

/// Frames 1 to [`FIRST_RUN`] under `from`, the face masked on the last.
/// Frame `FIRST_RUN + 1` then waits in the cover while `FIRST_RUN + 2` is
/// planned under `from` (the inference thread reads the settings before
/// its detector runs, so waiting for the detector's frame is enough); the
/// settings change to `to`; both pairs are drawn, and frame `FIRST_RUN + 3`,
/// the first planned under `to`, after them. Asserts that the two pairs
/// in flight are drawn masked by a cover of `from`, the next by one of
/// `to`'s kind, with no neutral frame between.
fn race_a_change_of_settings(from: MaskKind, to: Settings) -> Harness {
    let track = READY_FACE.generate().1;
    let held = FIRST_RUN + 1;
    let mut harness = kind_race_setup(from, held).start();
    harness.next();
    for n in 1..FIRST_RUN {
        harness.send(n, time_of(n));
    }
    let sent = harness.send(FIRST_RUN, time_of(FIRST_RUN));
    masked_by(&harness, &sent, FIRST_RUN, &track, from);
    harness.deliver(held, time_of(held));
    harness.cover.wait_held(1);
    harness.deliver(held + 1, time_of(held + 1));
    harness.detector.wait_frame(held + 1);
    harness.pipeline().set_settings(to);
    harness.cover.release();
    for n in [held, held + 1] {
        let sent = sent_through(&mut harness, n);
        let last = sent.last().expect("a sent frame");
        masked_by(&harness, last, n, &track, from);
    }
    let next = held + 2;
    harness.deliver(next, time_of(next));
    let sent = sent_through(&mut harness, next);
    let last = sent.last().expect("a sent frame");
    masked_by(&harness, last, next, &track, to.render.mask_kind);
    harness
}

#[test]
fn a_pair_is_drawn_with_the_kind_it_was_judged_under() {
    let (from, to) = (MaskKind::Dental, MaskKind::ThreePanel);
    let harness = race_a_change_of_settings(from, hold_of(to));
    assert_eq!(harness.cover.built_kinds(), [from, to]);
}

#[test]
fn a_pair_is_drawn_with_the_kind_it_was_judged_under_the_other_way_round() {
    let (from, to) = (MaskKind::ThreePanel, MaskKind::Dental);
    let harness = race_a_change_of_settings(from, hold_of(to));
    assert_eq!(harness.cover.built_kinds(), [from, to]);
}

/// The kind and the colour changed together: the pairs in flight ask for
/// the old kind with the new colour (a second build), the next pair for
/// the new kind (a third), and no more.
#[test]
fn a_change_of_kind_with_another_field_rebuilds_at_most_twice() {
    let (from, to) = (MaskKind::Dental, MaskKind::ThreePanel);
    let mut changed = hold_of(to);
    changed.render.colour = OTHER_COLOUR;
    let harness = race_a_change_of_settings(from, changed);
    assert_eq!(harness.cover.built_kinds(), [from, from, to]);
    assert_eq!(harness.cover.builds(), 3);
}

/// A stand, then `change` to the hold's settings: the next frame, whose
/// plan asks to stand, as sent, and its picture's hint.
fn live_after_a_stand_and(change: fn(&mut Settings)) -> (Sent, MaskHint) {
    let mut harness = Setup {
        verdicts: script(masked_on_the_first_run),
        settings: mask_hold_settings(),
        preview: Preview::On,
        ..Setup::default()
    }
    .start();
    stood_after_the_first_run(&mut harness);
    let mut changed = mask_hold_settings();
    change(&mut changed);
    harness.pipeline().set_settings(changed);
    let live_at = STOOD + 1;
    let (live, hint) = send_hinted(&mut harness, live_at, time_of(live_at));
    assert!(harness.cover.stand_requested(live_at), "premise");
    assert!(left_as_the_frame(&live, live_at, face_a()), "{live:?}");
    let status = harness.wait_status(|status| !status.published_stood);
    assert!(status.published_unmasked, "not reported unmasked");
    (live, hint)
}

/// The rebuild drops the kept frame, as a colour change does: the frame
/// that asks to stand is drawn live, face A left as the frame (the hold's
/// first mask was placed on frame 4; ADR-0004's amendment of 2026-12-21),
/// and the hint says so. This also pins that a change of the mask's shape
/// starts no new hold: the landmarker is not rebuilt for a kind (the kind
/// travels with each frame to the gate, `inference.rs`
/// `TrackedFrame::kind`), no neutral frame comes, and so no blur returns.
#[test]
fn a_change_of_kind_ends_a_standing_picture_as_a_colour_change_does() {
    let (by_kind, kind_hint) = live_after_a_stand_and(|settings| {
        settings.render.mask_kind = MaskKind::ThreePanel;
    });
    assert_eq!(kind_hint, MaskHint::Unmasked);
    let (by_colour, colour_hint) = live_after_a_stand_and(|settings| {
        settings.render.colour = OTHER_COLOUR;
    });
    assert_eq!(colour_hint, kind_hint);
    assert_eq!(by_colour, by_kind);
}

/// The freeze with frame 4 frozen, then `change` to its settings: frame 5,
/// still frozen by the plan, as sent.
fn frozen_then(change: fn(&mut Settings)) -> Sent {
    let mut harness = Setup {
        detect: script(|n| match n {
            1 | 2 => one(face_a()),
            _ => NOTHING,
        }),
        settings: freeze(),
        limits: PATIENT,
        ..Setup::default()
    }
    .start();
    harness.next();
    harness.send(1, 0);
    harness.send(2, 33);
    harness.send(3, 66);
    assert_eq!(harness.send(4, 700).policy, FROZEN, "premise");
    let mut changed = freeze();
    change(&mut changed);
    harness.pipeline().set_settings(changed);
    harness.send(5, 733)
}

/// The rebuild drops the frame the freeze keeps, as a colour change does:
/// the solid cover is sent, in each case black, whatever the colour.
#[test]
fn a_change_of_kind_ends_the_freeze_as_a_colour_change_does() {
    let solid = PolicyOutput::FaceNotFound(FaceLostSetting::WholeFrameCover);
    let changes: [fn(&mut Settings); 2] = [
        |settings| settings.render.mask_kind = MaskKind::ThreePanel,
        |settings| settings.render.colour = OTHER_COLOUR,
    ];
    for change in changes {
        let sent = frozen_then(change);
        assert_eq!(sent.policy, solid, "{sent:?}");
        assert!(filled(&sent, whole_frame(), WHOLE_FRAME_BLACK), "{sent:?}");
    }
}

/// Whether frame `n`, just sent as `sent` with `status` counting it, shows
/// a face masked by the facts the output's "a mask started" line is
/// decided from (`mask_drawn` in `pipeline/output.rs`): it covers and did
/// not stand, its plan draws a `Mask` region, and the cover did not blur
/// it. The line is logged on each frame of this kind that follows one
/// that is not.
fn shows_a_mask(harness: &Harness, sent: &Sent, n: u32, status: &Status) -> bool {
    matches!(sent.policy, PolicyOutput::Covered | PolicyOutput::Holding)
        && !status.published_stood
        && !status.published_mask_blurred
        && harness
            .cover
            .draws(n)
            .iter()
            .any(|draw| matches!(draw, RegionDraw::Mask(_)))
}

/// A face shown masked, which the gate then answers keep-only under both
/// kinds (it could not start a mask again): a change of kind keeps it
/// masked, drawn by a cover of the new kind, with no stand, no blur hint
/// and one mask episode only (so one "a mask started"), counted from the
/// probe and the status rather than from the log.
#[test]
fn a_change_of_kind_does_not_clear_the_hold() {
    let track = READY_FACE.generate().1;
    let mut harness = Setup {
        verdicts: script(|n| {
            if n == FIRST_RUN {
                [GateStep::Ready; 2]
            } else {
                [GateStep::Keep; 2]
            }
        }),
        settings: hold_of(MaskKind::Dental),
        stamp_kind: true,
        preview: Preview::On,
        ..real_gate_setup(&[&READY_FACE], |_| 0)
    }
    .start();
    hinted_start(&mut harness);
    let change = FIRST_RUN + 2;
    let (mut shown, mut starts) = (false, 0);
    for n in 1..=REAL_LAST {
        if n == change {
            harness
                .pipeline()
                .set_settings(hold_of(MaskKind::ThreePanel));
        }
        let (sent, hint) = send_hinted(&mut harness, n, time_of(n));
        let status = status_of_frame(&harness, n);
        let masked = shows_a_mask(&harness, &sent, n, &status);
        starts += usize::from(masked && !shown);
        shown = masked;
        // Before its first landmark run the face is blurred, and the hint
        // says so; from that run on it is masked.
        if n >= FIRST_RUN {
            assert_eq!(hint, MaskHint::NoBlur, "frame {n}");
            let kind = if n < change {
                MaskKind::Dental
            } else {
                MaskKind::ThreePanel
            };
            masked_by(&harness, &sent, n, &track, kind);
            assert!(masked, "frame {n}: no mask shown");
        }
    }
    assert_eq!(starts, 1, "mask episodes");
}

const RENDER_FATAL: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

/// A build that fails `Fatal` for a pair planned under the old kind, while
/// the transport's start fails: when a start then succeeds, the status
/// names the cover's failure (the clear does not file it under the
/// current settings, for which nothing failed); a pair of the current
/// kind then builds, and its sent frame clears the error.
#[test]
fn a_failed_build_for_a_pairs_kind_is_reported_and_cleared() {
    let (mut harness, driver) = start_driven(
        false,
        Setup {
            detect: script(|n| {
                if n == 1 {
                    Step::Hold([Some(face_a()), None])
                } else {
                    one(face_a())
                }
            }),
            cover_builds: script(|build| (build == 0).then_some(RENDER_FATAL)),
            settings: hold_of(MaskKind::Dental),
            limits: PATIENT,
            frame_wait: FrameWait::Quiet,
            ..Setup::default()
        },
    );
    harness.deliver(1, time_of(1));
    harness.detector.wait_held(1);
    harness
        .pipeline()
        .set_settings(hold_of(MaskKind::ThreePanel));
    harness.detector.release();
    harness.wait_status(|status| status.output == Some(RENDER_FATAL));
    assert_eq!(harness.cover.built_kinds(), [MaskKind::Dental]);
    // A pass with no pair tries the start again, which fails.
    harness.wait_status(|status| status.output == Some(ABSENT));
    driver.set_present(true);
    let status = harness.wait_status(|status| status.transport_start.is_none());
    assert_eq!(status.output, Some(RENDER_FATAL), "the cover's failure");
    harness.deliver(2, time_of(2));
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    assert!(covered(&sent, 2, face_a()), "{sent:?}");
    let status = harness.wait_status(|status| status.output.is_none());
    assert_eq!(status.transport_start, None);
    assert_eq!(
        harness.cover.built_kinds(),
        [MaskKind::Dental, MaskKind::ThreePanel]
    );
}
/// The ready face with its detector's nose point moved by (18, -4), to
/// (82, 34): mostly sideways (0.9 of the face's 20 px between the eyes), to
/// where the dental mask's side reaches higher than the three-panel one's.
/// Measured on the shipped shapes at the face's fitted pose, the dental
/// mask covers that point (2 px inside its outline) and the three-panel
/// mask does not (1 px outside), as the largest r for which every offset of
/// up to r px in x and y keeps the answer; the mouth corners stay under
/// both. The margins are pixels of this 128x72 frame, thin because the face
/// is small, not by mistake: the move is the one with the largest margins
/// to both outlines of those found by searching the nose and both mouth
/// corners among the moves `mask_ready` lets start, and the whole-loop test
/// below does not assert them again in its body
/// (`pipeline::tests::the_gate_tests_against_the_frames_kind` proves the
/// same on a larger face with 5 px each side).
const FIRST_SHAPE_ONLY_FACE: GeneratedFace = GeneratedFace {
    nose_shift: [18, -4],
    ..READY_FACE
};

/// The whole loop with the product's gate (`GateStep::Real`) under each
/// kind of the shared settings, on a face only the dental mask covers:
/// masked under the dental kind, blurred under the three-panel kind, and
/// every sent frame covered in both.
#[test]
fn a_face_only_the_dental_mask_covers_is_masked_under_dental_and_blurred_under_three_panel() {
    let faces = [&FIRST_SHAPE_ONLY_FACE];
    let track = FIRST_SHAPE_ONLY_FACE.generate().1;
    let cases = [
        (MaskKind::Dental, RegionDraw::Mask(Slot::First)),
        (MaskKind::ThreePanel, RegionDraw::Blur),
    ];
    for (kind, draw) in cases {
        let mut harness = Setup {
            settings: hold_of(kind),
            ..real_gate_setup(&faces, |_| 0)
        }
        .start();
        harness.next();
        for n in 1..=REAL_LAST {
            let sent = harness.send(n, time_of(n));
            assert!(!is_neutral(&sent), "{kind:?}, frame {n}");
            if n < FIRST_RUN || draw == RegionDraw::Blur {
                let rect = FIRST_SHAPE_ONLY_FACE.rect;
                assert!(covered(&sent, n, rect), "{kind:?}, frame {n}: {sent:?}");
            } else {
                assert!(masked(&sent, n, &track), "{kind:?}, frame {n}: {sent:?}");
                let status = status_of_frame(&harness, n);
                assert!(!status.published_mask_blurred, "{kind:?}, frame {n}");
            }
            if n >= FIRST_RUN {
                assert_eq!(harness.cover.draws(n), [draw], "{kind:?}, frame {n}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Covering switched off (ADR-0004, amendment of 2026-12-13). The harness's
// cover is the real `FrameCover`, which draws a `NotCovering` plan as the
// camera picture unchanged (no background effect), so a bare frame shows.

/// The frame the switch-back tests turn on: its pair is planned with
/// covering off and reaches the output after the output read it on.
const K: u32 = 4;

/// The harness's settings with covering as given.
fn covering(covering: Covering) -> Settings {
    Settings {
        covering,
        ..settings(FaceLostSetting::StrongBlur)
    }
}

/// Frame `n` sent with covering off: the camera picture, face A bare.
fn sent_bare(sent: &Sent, n: u32) -> bool {
    sent.policy == PolicyOutput::NotCovering
        && sent.fallback.is_none()
        && frame_number(&sent.bytes) == Some(n)
        && bare_pixels(sent, n, face_a()) == (face_a().width * face_a().height) as usize
}

/// A harness with covering off, the preview on, frames 1 to `held - 1`
/// sent bare and the preview drained.
fn off_until(cover: Script<CoverStep>, held: u32) -> Harness {
    off_until_under(cover, held, PACED)
}

/// As [`off_until`] under `limits`, with no capture timeout unless a test
/// publishes one. Frames sent again under short limits are passed over.
fn off_until_under(cover: Script<CoverStep>, held: u32, limits: Limits) -> Harness {
    let mut harness = Setup {
        settings: covering(Covering::Off),
        cover,
        preview: Preview::On,
        limits,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..held {
        harness.deliver(n, time_of(n));
        let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(n));
        assert!(sent_bare(&sent, n), "premise, frame {n}: {sent:?}");
    }
    assert!(harness.take_preview().is_some(), "premise: a picture");
    harness
}

/// Covering off; the cover held on frame `K - 1`; frame `K` delivered and
/// its planning begun (the detector runs after the frame's settings were
/// read, so frame `K` is planned with covering off); then covering on and
/// the cover released. Deterministic: frame `K + 1` is delivered only by
/// the test, after this returns.
fn switched_on_while_frame_k_waits() -> Harness {
    switched_on_while_frame_k_waits_under(PACED)
}

/// As [`switched_on_while_frame_k_waits`] under `limits`.
fn switched_on_while_frame_k_waits_under(limits: Limits) -> Harness {
    let hold = script(|n| {
        if n == K - 1 {
            CoverStep::Hold
        } else {
            CoverStep::Draw
        }
    });
    let mut harness = off_until_under(hold, K - 1, limits);
    harness.deliver(K - 1, time_of(K - 1));
    harness.cover.wait_held(1);
    harness.deliver(K, time_of(K));
    harness.detector.wait_frame(K);
    harness.pipeline().set_settings(covering(Covering::On));
    harness.cover.release();
    harness
}

/// Frames `K - 1` (drawn, then refused by the check before it leaves) and
/// `K` (refused before it is drawn) are both skipped: the count of two is
/// also the premise that frame `K` was planned with covering off, since a
/// covered pair is never skipped. Every frame sent after them is covered,
/// none is neutral, all within the output limit.
#[test]
fn a_not_covering_pair_drawn_after_covering_is_switched_on_is_never_sent_bare() {
    let mut harness = switched_on_while_frame_k_waits();
    let status = harness.wait_status(|status| status.timing.skipped_not_covering == 2);
    assert_eq!(status.published, Some(PolicyOutput::NotCovering));
    for n in K + 1..K + 4 {
        let sent = harness.send(n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    assert_eq!(harness.status_now().timing.skipped_not_covering, 2);
}

/// THE SECOND CHECK: the cover is held while it draws frame `K` itself,
/// so the check before the draw read covering off and let the pair
/// through; covering is switched on before the draw ends. Frame `K` is
/// neither sent nor offered to the preview, and the window's state stays
/// the last frame sent (covering off) until a covered one is sent.
#[test]
fn a_not_covering_pair_drawn_after_covering_is_switched_on_is_never_sent_bare_when_the_change_lands_between_the_read_and_the_send()
 {
    let hold = script(|n| {
        if n == K {
            CoverStep::Hold
        } else {
            CoverStep::Draw
        }
    });
    let mut harness = off_until(hold, K);
    let before = harness.wait_status(|status| status.sent == u64::from(K));
    harness.deliver(K, time_of(K));
    harness.cover.wait_held(1);
    harness.pipeline().set_settings(covering(Covering::On));
    harness.cover.release();
    let after = harness.wait_status(|status| status.timing.skipped_not_covering == 1);
    assert_eq!(after.sent, before.sent, "frame {K} was sent");
    assert_eq!(after.published, Some(PolicyOutput::NotCovering));
    assert_eq!(after.composed_frames, before.composed_frames + 1);
    assert!(harness.take_preview().is_none(), "frame {K} was previewed");
    let n = K + 1;
    let sent = harness.send(n, time_of(n));
    assert!(covered(&sent, n, face_a()), "{sent:?}");
}

/// A PIN, not a test of new code: `may_hold` compares the whole settings,
/// so once `covering` is one of their fields a bare frame held before the
/// switch is not sent again after the output read it. At most one send
/// again may be in flight before that read; the frame after is the
/// neutral one, at the output limit.
#[test]
fn a_bare_frame_held_before_the_switch_back_is_not_sent_again() {
    let mut harness = Setup {
        settings: covering(Covering::Off),
        limits: WATCHDOG,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    harness.deliver(1, time_of(1));
    let sent = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(1));
    assert!(sent_bare(&sent, 1), "premise: {sent:?}");
    harness.pipeline().set_settings(covering(Covering::On));
    harness.skip_sent();
    let (mut next, mut resent) = harness.next_resent();
    if resent {
        (next, resent) = harness.next_resent();
    }
    assert!(!resent && is_neutral(&next), "{next:?}");
}

/// After the skips, with no new pair, the output holds nothing and waits
/// the output limit from the last skip before it sends the neutral frame
/// itself (`output.rs`, the wait after every `send_pair`): the next frame
/// sent is that neutral frame, not a bare one sent again. Its arrival time
/// after the skips is printed for the record; the frame's cause is the
/// test's check.
#[test]
fn after_a_skip_with_no_new_pair_the_neutral_frame_comes_at_the_output_limit() {
    let mut harness = switched_on_while_frame_k_waits_under(WATCHDOG);
    harness.wait_status(|status| status.timing.skipped_not_covering == 2);
    let skipped = Instant::now();
    let before = harness.status_now().sent;
    let (sent, resent) = harness.next_resent();
    let waited = skipped.elapsed();
    assert!(is_neutral(&sent) && !resent, "{sent:?}");
    let status = harness.wait_status(|status| status.sent > before);
    assert_eq!(status.neutral_cause, Some(NeutralCause::NoPairInTime));
    assert_eq!(status.timing.skipped_not_covering, 2);
    eprintln!(
        "neutral frame {waited:?} after the skips; output limit {:?}, refresh {:?}",
        WATCHDOG.output_limit,
        WATCHDOG.refresh()
    );
}

#[test]
fn a_skipped_pair_is_never_offered_to_the_preview() {
    let mut harness = switched_on_while_frame_k_waits();
    harness.wait_status(|status| status.timing.skipped_not_covering == 2);
    assert!(
        harness.take_preview().is_none(),
        "a skipped pair was previewed"
    );
    let n = K + 1;
    harness.send(n, time_of(n));
    let picture = preview_of(&mut harness, PolicyOutput::Covered);
    assert!(covered(&picture, n, face_a()), "{picture:?}");
}

#[test]
fn nothing_is_skipped_in_a_run_with_covering_on() {
    let mut harness = Setup::default().start();
    assert!(is_neutral(&harness.next()));
    for n in 1..=6 {
        let sent = harness.send(n, time_of(n));
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    assert_eq!(harness.status_now().timing.skipped_not_covering, 0);
}

/// A pair planned with covering off and too old when taken goes neutral
/// as any late pair does, covering on or off: it is not skipped.
#[test]
fn a_late_not_covering_pair_is_dropped_as_any_late_pair() {
    let mut harness = Setup {
        settings: covering(Covering::Off),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    assert!(sent_bare(&harness.send(1, time_of(1)), 1));
    harness.set_clock(100_000);
    harness.deliver_ahead_of_clock(2, time_of(2), size());
    let sent = harness.next();
    assert!(is_neutral(&sent), "{sent:?}");
    let status = harness.wait_status(|status| status.late == 1);
    assert_eq!(status.timing.skipped_not_covering, 0);
}

/// The reverse switch: pairs planned with covering on and drawn after it
/// was switched off are drawn covered; the next pair is planned bare.
#[test]
fn a_pair_with_regions_drawn_after_covering_is_switched_off_is_drawn_covered() {
    let mut harness = Setup {
        cover: script(|n| {
            if n == K - 1 {
                CoverStep::Hold
            } else {
                CoverStep::Draw
            }
        }),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    for n in 1..K - 1 {
        assert!(covered(&harness.send(n, time_of(n)), n, face_a()));
    }
    harness.deliver(K - 1, time_of(K - 1));
    harness.cover.wait_held(1);
    harness.deliver(K, time_of(K));
    harness.detector.wait_frame(K);
    harness.pipeline().set_settings(covering(Covering::Off));
    harness.cover.release();
    for n in [K - 1, K] {
        let sent = harness.next();
        assert!(covered(&sent, n, face_a()), "frame {n}: {sent:?}");
    }
    let n = K + 1;
    let sent = harness.send(n, time_of(n));
    assert!(sent_bare(&sent, n), "{sent:?}");
}

/// The mandatory "model errors or reports a timeout" case under covering
/// off: the neutral frame at once, never the camera picture.
#[test]
fn covering_off_still_goes_neutral_on_a_detector_error() {
    let detect_error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let mut harness = Setup {
        settings: covering(Covering::Off),
        detect: script(move |n| {
            if n == 2 {
                Step::Fail(detect_error)
            } else {
                one(face_a())
            }
        }),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    assert!(sent_bare(&harness.send(1, time_of(1)), 1));
    let sent = harness.send(2, time_of(2));
    assert!(is_neutral(&sent), "{sent:?}");
    assert!(sent_bare(&harness.send(3, time_of(3)), 3));
}

#[test]
fn covering_off_still_goes_neutral_on_a_capture_error() {
    let mut harness = Setup {
        settings: covering(Covering::Off),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    assert!(sent_bare(&harness.send(1, time_of(1)), 1));
    harness.fail(NOT_FOUND);
    let sent = harness.next();
    assert!(is_neutral(&sent), "{sent:?}");
}

/// The mandatory "model returns nothing" case under covering off: after
/// the start-up wait the frame is the camera picture, not covered.
#[test]
fn the_model_returns_nothing_under_covering_off() {
    let mut harness = Setup {
        settings: covering(Covering::Off),
        detect: script(|_| NOTHING),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    assert!(is_neutral(&harness.send(1, 0)), "the start-up wait");
    let sent = harness.send(2, 600);
    assert_eq!(sent.policy, PolicyOutput::NotCovering, "{sent:?}");
    let whole = whole_frame();
    let all = (whole.width * whole.height) as usize;
    assert_eq!(bare_pixels(&sent, 2, whole), all);
}

#[test]
fn a_failed_landmark_build_under_covering_off_is_the_neutral_frame() {
    let mut harness = Setup {
        settings: Settings {
            covering: Covering::Off,
            ..mask_hold_settings()
        },
        landmarker_builds: script(|_| Some(POSE_RESTART)),
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    let sent = harness.send(1, time_of(1));
    assert!(is_neutral(&sent), "{sent:?}");
    assert_eq!(harness.landmarker.builds(), 1);
}

// ---------------------------------------------------------------------------
// "Show as is" withdrawn while pairs planned under it wait (the keeper's gate
// of the settings that need the window shown; ADR-0004, the extension of the
// amendment of 2026-12-13). A pair planned "show as is" is not sent while the
// loop's face-lost setting is another: checked when the pair is taken
// and again before it is offered to the preview and published. Nothing is
// detected, so every frame past the start-up wait is `FaceNotFound` under
// the setting it was planned with.

const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);
const BLURRED: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);

/// A harness under "show as is" that detects nothing, with `cover` and
/// `limits`, and no capture timeout unless a test publishes one: frame 1
/// (the start-up wait) handed over, then frame 2, 600 ms later, sent bare.
fn as_is_sent(cover: Script<CoverStep>, limits: Limits, preview: Preview) -> Harness {
    let mut harness = Setup {
        detect: script(|_| NOTHING),
        cover,
        settings: settings(FaceLostSetting::ShowAsIs),
        limits,
        preview,
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    harness.deliver(1, 0);
    harness.detector.wait_frame(1);
    harness.deliver(2, 600);
    let shown = harness.next_matching(|sent| frame_number(&sent.bytes) == Some(2));
    assert_eq!(shown.policy, AS_IS, "premise: {shown:?}");
    // The fake camera has frame 2 before the status counts it, and callers
    // take a snapshot of the status next.
    harness.wait_status(|status| status.published == Some(AS_IS));
    harness
}

/// [`as_is_sent`] under `limits`; then frame 3 held in its cover's draw
/// and frame 4 planned under "show as is", the setting changed to the
/// strong blur, and the cover released: frame 3 is skipped by the check
/// after its draw and frame 4 by the check before it. The count of two is
/// also the premise that frame 4 was planned under "show as is".
fn as_is_skipped_twice(limits: Limits) -> Harness {
    let hold = script(|n| {
        if n == 3 {
            CoverStep::Hold
        } else {
            CoverStep::Draw
        }
    });
    let mut harness = as_is_sent(hold, limits, Preview::Off);
    harness.deliver(3, 700);
    harness.cover.wait_held(1);
    harness.deliver(4, 800);
    harness.detector.wait_frame(4);
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    harness.cover.release();
    harness.wait_status(|status| status.timing.skipped_as_is == 2);
    harness
}

/// Both pairs inside the output limit; neither is sent, both are counted
/// as "show as is" skips and none as a covering one, and every frame after
/// the change is the strong blur.
#[test]
fn a_pair_planned_as_is_is_not_sent_after_the_setting_changed() {
    let mut harness = as_is_skipped_twice(PACED);
    let status = harness.status_now();
    assert!(status.timing.skipped_as_is >= 1);
    assert_eq!(status.timing.skipped_not_covering, 0);
    for n in 5..8 {
        let sent = harness.send(n, 900 + 100 * u64::from(n - 5));
        assert_eq!(sent.policy, BLURRED, "frame {n}: {sent:?}");
        assert_eq!(bare_pixels(&sent, n, whole_frame()), 0, "frame {n}");
    }
}

/// THE SECOND CHECK: the cover is held while it draws frame 3 itself, so
/// the check before the draw read "show as is" and let the pair through;
/// the setting changes before the draw ends. Frame 3 is composed, and
/// neither offered to the preview nor sent.
#[test]
fn a_pair_taken_before_the_change_is_neither_previewed_nor_published() {
    let hold = script(|n| {
        if n == 3 {
            CoverStep::Hold
        } else {
            CoverStep::Draw
        }
    });
    let mut harness = as_is_sent(hold, PACED, Preview::On);
    assert!(harness.take_preview().is_some(), "premise: a picture");
    let before = harness.status_now();
    harness.deliver(3, 700);
    harness.cover.wait_held(1);
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    harness.cover.release();
    let after = harness.wait_status(|status| status.timing.skipped_as_is == 1);
    assert_eq!(after.sent, before.sent, "frame 3 was sent");
    assert_eq!(after.composed_frames, before.composed_frames + 1);
    assert!(harness.take_preview().is_none(), "frame 3 was previewed");
    let sent = harness.send(4, 800);
    assert_eq!(sent.policy, BLURRED, "{sent:?}");
}

#[test]
fn a_pair_planned_as_is_is_sent_while_the_setting_stands() {
    let mut harness = as_is_sent(script(|_| CoverStep::Draw), PACED, Preview::Off);
    for n in 3..7 {
        let sent = harness.send(n, 600 + 100 * u64::from(n - 2));
        assert_eq!(sent.policy, AS_IS, "frame {n}: {sent:?}");
        assert_eq!(frame_number(&sent.bytes), Some(n));
    }
    assert_eq!(harness.status_now().timing.skipped_as_is, 0);
}

/// Through the real inference thread: a capture error's pair is planned
/// neutral whatever the settings, so neither check of the output can match
/// it, after "show as is" or after covering off; it is sent neutral at once
/// and counted as no skip.
#[test]
fn a_capture_error_pair_is_planned_neutral_after_show_as_is_and_after_covering_off() {
    let runs = [
        (
            settings(FaceLostSetting::ShowAsIs),
            settings(FaceLostSetting::StrongBlur),
            AS_IS,
        ),
        (
            covering(Covering::Off),
            covering(Covering::On),
            PolicyOutput::NotCovering,
        ),
    ];
    for (bare, then, policy) in runs {
        let mut harness = Setup {
            detect: script(|_| NOTHING),
            settings: bare,
            frame_wait: FrameWait::Quiet,
            ..Setup::default()
        }
        .start();
        assert!(is_neutral(&harness.next()));
        harness.send(1, 0);
        assert_eq!(harness.send(2, 600).policy, policy, "premise");
        harness.pipeline().set_settings(then);
        harness.fail(NOT_FOUND);
        let sent = harness.next();
        assert!(is_neutral(&sent), "{policy:?}: {sent:?}");
        let timing = harness.status_now().timing;
        assert_eq!(
            (timing.skipped_as_is, timing.skipped_not_covering),
            (0, 0),
            "{policy:?}"
        );
    }
}

/// The covering rule's two skips are counted as covering skips, and none
/// as a "show as is" one.
#[test]
fn a_covering_skip_is_counted_as_a_covering_skip() {
    let harness = switched_on_while_frame_k_waits();
    let status = harness.wait_status(|status| status.timing.skipped_not_covering == 2);
    assert_eq!(status.timing.skipped_as_is, 0);
}

/// After the skips the next pair, inside the output limit, is sent at once:
/// the very next frame sent is frame 5's strong blur (whose blur leaves no
/// frame tag to read), not the neutral frame.
#[test]
fn after_an_as_is_skip_the_next_pair_is_sent_without_a_neutral_frame_when_it_comes_within_the_output_limit()
 {
    let mut harness = as_is_skipped_twice(PACED);
    let sent = harness.send(5, 900);
    assert!(!is_neutral(&sent), "{sent:?}");
    assert_eq!(sent.policy, BLURRED);
}

/// With no new pair, the output holds nothing after the skips and sends
/// the neutral frame itself at the output limit, not the bare frame again.
#[test]
fn after_an_as_is_skip_the_neutral_frame_is_sent_when_it_does_not() {
    let mut harness = as_is_skipped_twice(WATCHDOG);
    harness.skip_sent();
    let before = harness.status_now().sent;
    let (sent, resent) = harness.next_resent();
    assert!(is_neutral(&sent) && !resent, "{sent:?}");
    let status = harness.wait_status(|status| status.sent > before);
    assert_eq!(status.neutral_cause, Some(NeutralCause::NoPairInTime));
    assert_eq!(status.timing.skipped_as_is, 2);
}

/// The mandatory "model returns nothing" case under the settings the gate
/// hands a loop (the strong blur in place of "show as is"): restates the
/// cover policy's existing behaviour under the handed settings. The whole
/// frame is blurred, never the camera picture.
#[test]
fn handed_settings_follow_cover_policy_when_model_returns_nothing() {
    let mut harness = as_is_sent(script(|_| CoverStep::Draw), PACED, Preview::Off);
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    let sent = harness.send(3, 700);
    assert_eq!(sent.policy, BLURRED, "{sent:?}");
    assert_eq!(bare_pixels(&sent, 3, whole_frame()), 0);
}

/// The mandatory "model errors or reports a timeout" case under the handed
/// settings: the neutral frame at once, restating existing behaviour.
#[test]
fn handed_settings_send_neutral_frame_when_model_errors_or_times_out() {
    let detect_error = StageError {
        stage: Stage::Detect,
        recovery: Recovery::Retry,
    };
    let mut harness = Setup {
        detect: script(move |n| {
            if n == 3 {
                Step::Fail(detect_error)
            } else {
                NOTHING
            }
        }),
        settings: settings(FaceLostSetting::ShowAsIs),
        frame_wait: FrameWait::Quiet,
        ..Setup::default()
    }
    .start();
    assert!(is_neutral(&harness.next()));
    harness.send(1, 0);
    assert_eq!(harness.send(2, 600).policy, AS_IS, "premise");
    harness
        .pipeline()
        .set_settings(settings(FaceLostSetting::StrongBlur));
    let sent = harness.send(3, 700);
    assert!(is_neutral(&sent), "{sent:?}");
    harness.fail(StageError::capture(CaptureErrorKind::Timeout));
    let sent = harness.next();
    assert!(is_neutral(&sent), "a capture timeout: {sent:?}");
}
