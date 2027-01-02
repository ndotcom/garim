// SPDX-License-Identifier: GPL-3.0-or-later
//! The window's per-pass logic on the fake loop: a real keeper starts real
//! pipelines from the shared harness, and `Preview::pass` runs inside a
//! headless egui pass at injected instants, without an event loop.
//!
//! The pixels are checked where the window puts them: the image uploaded to
//! the preview texture, read from the pass's texture delta. Passes are dated
//! an hour ahead, so the keeper counts the window as shown for the whole
//! test; each pass moves both clocks by 33 ms unless a test says otherwise.
//! `a_window_that_stops_passing_loses_its_camera_without_waiting` dates one
//! pass a lease in the past instead, so the keeper sees its lease lapsed.
//! Waits are on the keeper's views and turns and the virtual camera's
//! observer, each bounded by a guard; nothing sleeps.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

#[path = "pipeline/support.rs"]
#[expect(dead_code, reason = "this binary uses only part of the harness")]
mod support;

use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime};

use egui::epaint::ImageData;
use egui::epaint::textures::TexturesDelta;
use egui::{Color32, TextureId};
use garim_app::keeper::{
    CameraEnd, Keeper, LoopSource, LoopView, PASS_LEASE, Phase, Started, TICK,
};
use garim_app::pipeline::{Limits, Settings};
use garim_app::view_model::{Picture, Row, Tone};
use garim_app::window::pass::{PassOutput, Preview};
use garim_core::{CaptureErrorKind, FaceLostSetting, PolicyOutput, StageError};
use garim_vcam::{ReaderCount, SessionState};
use support::*;

/// Looks a wait for the keeper may take, each at most `TICK` long.
const LOOKS: u64 = 100;
const FRAME: Duration = Duration::from_millis(33);
const AS_IS: PolicyOutput = PolicyOutput::FaceNotFound(FaceLostSetting::ShowAsIs);

/// What one pass showed.
struct Shown {
    output: PassOutput,
    /// The policy of the picture the window holds after the pass.
    policy: Option<PolicyOutput>,
    texture: Option<TextureId>,
    /// The pixels uploaded to the drawn texture on this pass, if any.
    uploaded: Option<Vec<Color32>>,
    /// Textures other than the font atlas uploaded on this pass.
    uploads: usize,
}

/// A pass's texture uploads that no renderer took. Dropping it clears them,
/// as painting does: egui asserts in debug builds that an unhandled update
/// is cleared, not dropped, also while a failed test unwinds.
struct Unpainted(TexturesDelta);

impl Drop for Unpainted {
    fn drop(&mut self) {
        self.0.clear();
    }
}

struct Window {
    ctx: egui::Context,
    preview: Preview,
    feeds: mpsc::Receiver<Feed>,
    /// Every loop's feed, closed when the window drops.
    taken: Vec<Feed>,
    /// Frames the current loop's camera sent so far.
    sent: u64,
    now: (Instant, SystemTime),
    keeper: Option<Arc<Keeper>>,
}

fn window_of(
    setups: impl Fn(u64) -> Setup + Send + Sync + 'static,
    face_lost: FaceLostSetting,
) -> Window {
    let (feeds, received) = mpsc::channel();
    let source = FeedSource {
        setups: Arc::new(setups),
        feeds,
        started: 0,
    };
    window_on(Box::new(source), received, face_lost)
}

/// A window on `source`, whose loops' feeds arrive on `feeds`.
fn window_on(
    source: Box<dyn LoopSource>,
    feeds: mpsc::Receiver<Feed>,
    face_lost: FaceLostSetting,
) -> Window {
    let keeper = Keeper::spawn(source, settings(face_lost)).unwrap();
    Window {
        ctx: egui::Context::default(),
        preview: Preview::new(),
        feeds,
        taken: Vec::new(),
        sent: 0,
        now: (
            Instant::now() + Duration::from_secs(3600),
            SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000),
        ),
        keeper: Some(Arc::new(keeper)),
    }
}

fn window(detect: Script<Step>, face_lost: FaceLostSetting) -> Window {
    window_of(
        move |_| Setup {
            detect: Arc::clone(&detect),
            ..Setup::default()
        },
        face_lost,
    )
}

impl Window {
    fn keeper(&self) -> &Keeper {
        self.keeper.as_ref().unwrap()
    }

    /// Runs `call` with the keeper on another thread and returns its
    /// answer, failing when it takes longer than [`GUARD`]: a call that
    /// waits for a held stage fails here, with a message, instead of
    /// blocking the test thread until the runner ends it.
    fn answers<T: Send + 'static>(&self, call: impl FnOnce(&Keeper) -> T + Send + 'static) -> T {
        let keeper = Arc::clone(self.keeper.as_ref().unwrap());
        let (answer, answered) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let _ = answer.send(call(&keeper));
        });
        answered
            .recv_timeout(GUARD)
            .expect("the window's call waited behind the loop")
    }

    fn wait(&self, until: impl FnMut(&LoopView) -> bool) -> LoopView {
        let keeper = self.keeper();
        keeper
            .wait_for_view(until, LOOKS)
            .unwrap_or_else(|| panic!("the keeper never got there: {:?}", keeper.view()))
    }

    /// A pass one frame after the last; its texture upload is handled.
    fn pass(&mut self) -> Shown {
        self.now.0 += FRAME;
        self.now.1 += FRAME;
        self.pass_now()
    }

    /// A pass at `self.now`.
    fn pass_now(&mut self) -> Shown {
        self.run().0
    }

    /// A pass one frame after the last whose texture upload stays pending
    /// until the returned value drops, as when the renderer has not painted
    /// it yet.
    fn pass_unpainted(&mut self) -> (Shown, Unpainted) {
        self.now.0 += FRAME;
        self.now.1 += FRAME;
        self.run()
    }

    fn run(&mut self) -> (Shown, Unpainted) {
        let (ctx, now) = (self.ctx.clone(), self.now);
        let keeper = self.keeper.as_ref().unwrap();
        let preview = &mut self.preview;
        let mut output = None;
        let full = ctx.run_ui(egui::RawInput::default(), |ui| {
            output = Some(preview.pass(ui.ctx(), keeper, now));
        });
        let output = output.unwrap();
        let texture = output.texture.as_ref().map(egui::TextureHandle::id);
        let uploads = full
            .textures_delta
            .set
            .keys()
            .filter(|id| **id != TextureId::default())
            .count();
        let uploaded = texture
            .and_then(|id| full.textures_delta.set.get(&id))
            .and_then(|deltas| deltas.last())
            .map(|delta| match &delta.image {
                ImageData::Color(image) => image.pixels.clone(),
            });
        let shown = Shown {
            output,
            policy: self.preview.picture_policy(),
            texture,
            uploaded,
            uploads,
        };
        (shown, Unpainted(full.textures_delta))
    }

    /// Shows the window until loop `generation` runs and sent its start-up
    /// frame, then runs the pass that asks it for pictures.
    fn start(&mut self, generation: u64) {
        self.pass();
        self.wait(|view| {
            view.phase == Phase::Running
                && view.generation == generation
                && view.status.is_some_and(|status| status.sent >= 1)
        });
        let feed = self.feeds.recv_timeout(GUARD).expect("no loop was started");
        self.taken.push(feed);
        self.sent = 1;
        self.feed().observer().wait_for(1, GUARD).unwrap();
        self.pass();
    }

    /// Waits until the keeper finished a turn that began after this call.
    fn turn(&self) {
        assert!(
            self.keeper().wait_for_turn(GUARD),
            "the keeper did not turn"
        );
    }

    fn feed(&mut self) -> &mut Feed {
        self.taken.last_mut().unwrap()
    }

    /// Fails the capture with `error` and waits until the neutral frame it
    /// causes was sent and the status reports the error.
    fn fail(&mut self, error: StageError) {
        self.feed().fail(error);
        self.sent += 1;
        let sent = self.sent;
        self.feed().observer().wait_for(sent, GUARD).unwrap();
        self.wait(|view| {
            view.status
                .is_some_and(|status| status.capture == Some(error))
        });
    }

    /// Delivers frame `n` captured at `millis` and waits until it was sent.
    fn send(&mut self, n: u32, millis: u64) {
        self.feed().deliver(n, millis);
        self.sent += 1;
        let sent = self.sent;
        self.feed().observer().wait_for(sent, GUARD).unwrap();
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        for feed in &mut self.taken {
            feed.close();
        }
        drop(self.keeper.take());
    }
}

fn rgba([blue, green, red, _]: [u8; 4]) -> Color32 {
    Color32::from_rgb(red, green, blue)
}

/// Pixels of the uploaded picture equal to frame `n`'s camera pixel there.
fn bare_in(pixels: &[Color32], n: u32) -> usize {
    assert_eq!(pixels.len(), (WIDTH * HEIGHT) as usize);
    (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| pixels[(y * WIDTH + x) as usize] == rgba(camera_pixel(n, x, y)))
        .count()
}

fn is_neutral(pixels: &[Color32]) -> bool {
    pixels.iter().all(|pixel| *pixel == rgba(NEUTRAL))
}

fn nothing() -> Script<Step> {
    script(|_| NOTHING)
}

#[test]
fn preview_follows_cover_policy_when_model_returns_nothing() {
    let solid = FaceLostSetting::WholeFrameCover;
    for (face_lost, row) in [
        (FaceLostSetting::StrongBlur, Row::FaceNotFoundBlurred),
        (solid, Row::FaceNotFoundSolid),
    ] {
        let pixels = face_not_found(face_lost, row);
        assert_eq!(bare_in(&pixels, 2), 0, "{face_lost:?}");
    }
}

/// Runs frames 1 and 2 with nothing detected under `face_lost` and returns
/// the picture uploaded for frame 2, after checking its policy and row.
fn face_not_found(face_lost: FaceLostSetting, row: Row) -> Vec<Color32> {
    let mut window = window(nothing(), face_lost);
    window.start(1);
    window.send(1, 0);
    window.send(2, 600);
    let shown = window.pass();
    assert_eq!(shown.policy, Some(PolicyOutput::FaceNotFound(face_lost)));
    assert_eq!(shown.output.view.row, row);
    assert!(matches!(
        shown.output.view.picture,
        Picture::Preview { strip: Some(_) }
    ));
    shown.uploaded.expect("no picture was uploaded")
}

#[test]
fn preview_sends_neutral_frame_when_model_errors_or_times_out() {
    let failing = script(|n| match n {
        2 => Step::Fail(DETECT_RETRY),
        _ => one(face_a()),
    });
    let mut window = window(failing, FaceLostSetting::StrongBlur);
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    window.send(2, 100);
    let shown = window.pass();
    assert_eq!(shown.policy, Some(PolicyOutput::Neutral));
    assert_eq!(shown.output.view.row, Row::Preparing);
    assert!(is_neutral(
        &shown.uploaded.expect("no picture was uploaded")
    ));

    // Times out: the detector holds frame 2 past the output's limit.
    let held = script(|n| match n {
        2 => Step::Hold([Some(face_a()), None]),
        _ => one(face_a()),
    });
    let mut window = window_of(
        move |_| Setup {
            detect: Arc::clone(&held),
            limits: WATCHDOG,
            ..Setup::default()
        },
        FaceLostSetting::StrongBlur,
    );
    window.start(1);
    window.feed().deliver(1, 0);
    window.feed().deliver(2, 100);
    window.feed().detector.wait_held(1);
    // Frame 1 is sent again until it is older than the bound by its
    // capture. Frame 3 only moves the clock past it: it waits in the camera
    // behind frame 2, which the detector holds.
    window.feed().deliver(3, 1101);
    let observer = window.feed().observer();
    // Frames composed for their send, not sent again: the start-up frame,
    // frame 1, and neutral frames after the hold.
    let composed = move || {
        (0..observer.sent())
            .filter(|&n| observer.was_resent(n) == Some(false))
            .count()
    };
    window.wait(|view| {
        view.status
            .is_some_and(|status| status.composed == Some(PolicyOutput::Neutral) && composed() > 3)
    });
    let shown = window.pass();
    assert_eq!(shown.policy, Some(PolicyOutput::Neutral));
    assert_eq!(shown.output.view.row, Row::Preparing);
    assert!(is_neutral(
        &shown.uploaded.expect("no picture was uploaded")
    ));
}

/// The rows a view may show over a picture of `policy`.
fn rows_for(policy: PolicyOutput) -> &'static [Row] {
    match policy {
        AS_IS => &[Row::BareFaceSent, Row::BareFaceShownHere],
        PolicyOutput::Covered => &[Row::FaceCovered, Row::BareFaceSent],
        _ => panic!("not scripted: {policy:?}"),
    }
}

#[test]
fn the_window_shows_the_state_of_the_picture_it_draws() {
    let detect = script(|n| if n <= 2 { NOTHING } else { one(face_a()) });
    let mut window = window(detect, FaceLostSetting::ShowAsIs);
    window.start(1);
    window.send(1, 0);
    window.send(2, 600);
    let (bare, unpainted) = window.pass_unpainted();
    assert_eq!(bare.policy, Some(AS_IS));
    assert!(
        rows_for(AS_IS).contains(&bare.output.view.row),
        "{:?}",
        bare.output
    );
    // Frame 3 is covered, but its picture comes while egui still holds the
    // last upload: the window keeps the as-is picture and its state.
    // The status is written just after the observer counts the send, so
    // it is waited for, not read once.
    window.send(3, 700);
    window.wait(|view| view.status.and_then(|s| s.composed) == Some(PolicyOutput::Covered));
    let (kept, also) = window.pass_unpainted();
    assert_eq!(kept.policy, Some(AS_IS));
    assert_eq!(kept.output.view.row, Row::BareFaceShownHere);
    assert_ne!(kept.output.view.tone, Tone::Positive);
    drop((unpainted, also));
    window.send(4, 800);
    let covered = window.pass();
    assert_eq!(covered.policy, Some(PolicyOutput::Covered));
    assert_eq!(covered.output.view.row, Row::FaceCovered);
}

#[test]
fn show_as_is_in_the_preview_with_no_reader_is_warned() {
    let mut window = window_of(
        |_| Setup {
            detect: script(|_| NOTHING),
            camera: Box::new(|camera| {
                camera.set_readers(ReaderCount::Known(0));
                camera.set_session(SessionState::Owner);
            }),
            ..Setup::default()
        },
        FaceLostSetting::ShowAsIs,
    );
    window.start(1);
    window.send(1, 0);
    window.send(2, 600);
    let shown = window.pass();
    assert_eq!(shown.policy, Some(AS_IS));
    let view = &shown.output.view;
    assert_eq!(view.row, Row::BareFaceShownHere);
    assert_eq!(view.tone, Tone::Warning);
    let strip = view.bare_output_warning().map(|message| message.id());
    assert_eq!(strip, Some("state-strip-as-is-not-sent"));
    assert!(shown.output.strip_shown);
    // Control: the oracle sees a bare picture where there is one.
    let pixels = shown.uploaded.expect("no picture was uploaded");
    assert_eq!(bare_in(&pixels, 2), (WIDTH * HEIGHT) as usize);
}

#[test]
fn a_stopped_loop_clears_the_picture_and_stops_wanting() {
    let mut window = window_of(
        |_| Setup {
            cover: script(|n| {
                if n == 2 {
                    CoverStep::Hold
                } else {
                    CoverStep::Draw
                }
            }),
            ..Setup::default()
        },
        FaceLostSetting::StrongBlur,
    );
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    // Frame 2 holds the output, so the stop stays in `Stopping`.
    window.feed().deliver(2, 100);
    window.feed().cover.wait_held(1);
    window.answers(Keeper::not_shown);
    // `Stopping` is first published with the camera's end awaited, when the
    // row is "closing the camera"; the row asserted below needs the end
    // returned. The held cover keeps the join, so this state stays.
    window.wait(|view| view.phase == Phase::Stopping && view.camera_end == CameraEnd::NotAwaited);
    let shown = window.pass();
    assert_eq!(shown.texture, None);
    assert_eq!(shown.policy, None);
    assert_eq!(shown.output.view.row, Row::Stopped);
    assert!(matches!(shown.output.view.picture, Picture::Nothing { .. }));
    assert_eq!(
        window.preview.reader_generation(),
        None,
        "a reader was kept"
    );
}

#[test]
fn a_gap_between_passes_shows_no_picture_from_before() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    // A sleep: the monotonic clock moved one frame, the wall clock two
    // seconds.
    window.now.0 += FRAME;
    window.now.1 += Duration::from_secs(2);
    let shown = window.pass_now();
    assert_eq!(shown.texture, None);
    assert_eq!(shown.policy, None);
    window.send(2, 100);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
}

/// Shows loop 1 with a covered picture, stops it, and has the keeper start
/// loop 2 without a pass in between.
fn second_loop() -> Window {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    assert_eq!(window.preview.reader_generation(), Some(1));
    window.keeper().not_shown();
    window.wait(|view| view.phase == Phase::Idle);
    window.keeper().shown(window.now.0);
    window.wait(|view| view.phase == Phase::Running && view.generation == 2);
    window
}

#[test]
fn a_new_loop_starts_with_no_picture() {
    let mut window = second_loop();
    let shown = window.pass();
    assert_eq!(shown.texture, None);
    assert_eq!(shown.policy, None);
    let feed = window.feeds.recv_timeout(GUARD).expect("no second loop");
    window.taken.push(feed);
    window.wait(|view| view.status.is_some_and(|status| status.sent >= 1));
    window.sent = 1;
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
}

#[test]
fn the_reader_is_dropped_with_its_loop() {
    let mut window = second_loop();
    window.pass();
    assert_eq!(window.preview.reader_generation(), Some(2));
}

#[test]
fn idle_clears_the_picture_and_releases_the_camera() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    window
        .preview
        .idle(window.keeper.as_ref().unwrap(), Some(false));
    assert_eq!(window.preview.picture_policy(), None);
    window.wait(|view| view.phase == Phase::Idle);
}

/// What is asserted: the pass after the frames, dated one frame later by
/// both clocks (so the gap rule clears nothing), asks for pictures again and
/// finds none of the frames delivered while the window was idle; only a
/// frame delivered after that pass reaches the window. The passes are dated
/// an hour ahead, so the keeper never ends the copies here: only `idle` can.
/// The keeper ending the copies when the lease lapses while a reader keeps
/// the loop is covered by `tests/keeper.rs`
/// (`a_reader_keeps_the_loop_when_the_window_is_not_shown_and_copies_stop`).
#[test]
fn idle_stops_the_preview_copies() {
    let mut window = window_of(
        |_| Setup {
            camera: Box::new(|camera| camera.set_readers(ReaderCount::Known(1))),
            ..Setup::default()
        },
        FaceLostSetting::StrongBlur,
    );
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    window.preview.idle(window.keeper.as_ref().unwrap(), None);
    window.send(2, 100);
    window.send(3, 200);
    let shown = window.pass();
    assert_eq!(shown.texture, None);
    assert_eq!(shown.policy, None);
    assert_eq!(shown.uploads, 0);
    window.send(4, 300);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
}

/// The keeper compares the instant of the last pass with its own clock, so
/// a pass dated a lease and a tick in the past lapses the lease at the
/// keeper's next turn, without waiting for time to pass. With no reader the
/// loop is then stopped and the camera closed.
#[test]
fn a_window_that_stops_passing_loses_its_camera_without_waiting() {
    let mut window = window_of(
        |_| Setup {
            camera: Box::new(|camera| camera.set_readers(ReaderCount::Known(0))),
            ..Setup::default()
        },
        FaceLostSetting::StrongBlur,
    );
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    window.now.0 = Instant::now()
        .checked_sub(PASS_LEASE + TICK)
        .expect("the monotonic clock is too young for this test");
    window.pass_now();
    window.turn();
    window.turn();
    assert_eq!(window.keeper().view().phase, Phase::Idle);
    assert!(
        window.feed().closer().is_closed(),
        "the camera is still open"
    );
}

#[test]
fn the_first_pass_after_a_minimise_shows_no_old_picture() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    window
        .preview
        .idle(window.keeper.as_ref().unwrap(), Some(false));
    // One keeper turn sees the window gone and stops the loop, so what
    // follows does not race the stop.
    assert!(
        window.keeper().wait_for_turn(GUARD),
        "the keeper did not turn"
    );
    let shown = window.pass();
    assert_eq!(shown.texture, None);
    assert_eq!(shown.policy, None);
    assert_eq!(shown.uploads, 0);
    window.start(2);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
}

/// A device change as the harness can make one today: a capture error in
/// the middle of the stream, then frames of a new capture generation, as
/// the pipeline's own wake test does it. The error is a `Timeout`, which
/// the loop retries at once; an unplugged camera (`NotFound`) makes the
/// loop pause for the capture timeout (30 s in these tests) before it
/// reads again. The harness's frame size is fixed, so a change of size
/// between frames is not covered here; the texture's replacement on
/// another size is tested in `picture.rs`.
#[test]
fn a_device_change_shows_the_neutral_frame_then_the_new_picture() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.send(1, 0);
    assert_eq!(window.pass().policy, Some(PolicyOutput::Covered));
    window.fail(StageError::capture(CaptureErrorKind::Timeout));
    let shown = window.pass();
    assert_eq!(shown.policy, Some(PolicyOutput::Neutral));
    assert_eq!(shown.output.view.row, Row::Preparing);
    assert_ne!(shown.output.view.tone, Tone::Positive);
    assert!(is_neutral(
        &shown.uploaded.expect("no picture was uploaded")
    ));
    // The first frame of the new device is neutral too (a new capture
    // generation); the next is covered.
    window.send(2, 3_600_000);
    window.send(3, 3_600_100);
    let shown = window.pass();
    assert_eq!(shown.policy, Some(PolicyOutput::Covered));
    assert_eq!(shown.output.view.row, Row::FaceCovered);
}

#[test]
fn a_live_loop_without_camera_permission_uploads_nothing() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.fail(StageError::capture(CaptureErrorKind::Permission));
    for _ in 0..3 {
        let shown = window.pass();
        assert_eq!(shown.output.view.row, Row::CameraPermissionOff);
        assert_eq!(shown.texture, None);
        assert_eq!(shown.policy, None);
        assert_eq!(shown.uploads, 0);
    }
}

/// A window whose loop's first transport start failed with a recovery that
/// is not "wait for device", after the pass that drew the start-up frame of
/// that failed pass. The fake transport fails one start only
/// (`fail_next_start`) and is owned by the output thread once scripted, so
/// the failure cannot be re-armed: the camera's script waits until the
/// window has adopted the reader and asked for pictures, so the start-up
/// frame composed in the failed pass reaches the preview. No frame is
/// delivered here: the next pass would try a start again, and it succeeds.
fn not_connected() -> (Window, Shown) {
    let (release, wait) = mpsc::channel::<()>();
    let wait = std::sync::Mutex::new(Some(wait));
    let mut window = window_of(
        move |_| {
            let wait = wait.lock().unwrap().take();
            Setup {
                camera: Box::new(move |camera| {
                    if let Some(wait) = wait {
                        // Unbounded: the test's send ends it, and so does
                        // the sender's drop when the test leaves another way.
                        let _ = wait.recv();
                    }
                    camera.fail_next_start(OUTPUT_RETRY);
                }),
                ..Setup::default()
            }
        },
        FaceLostSetting::StrongBlur,
    );
    window.pass();
    window.wait(|view| view.phase == Phase::Running && view.generation == 1);
    // Adopts the reader and asks it for pictures.
    window.pass();
    assert_eq!(window.preview.reader_generation(), Some(1));
    release.send(()).unwrap();
    window.wait(|view| {
        view.status.is_some_and(|status| {
            status.transport_start == Some(OUTPUT_RETRY) && status.composed_frames >= 1
        })
    });
    let feed = window
        .feeds
        .recv_timeout(GUARD)
        .expect("no loop was started");
    window.taken.push(feed);
    let shown = window.pass();
    (window, shown)
}

#[test]
fn a_failed_transport_start_shows_not_connected_with_the_picture() {
    let (mut window, shown) = not_connected();
    let view = &shown.output.view;
    assert_eq!(view.row, Row::NotFeeding, "{:?}", shown.output);
    assert_eq!(view.tone, Tone::Warning);
    assert!(matches!(view.picture, Picture::Preview { .. }));
    assert_eq!(
        view.strip().map(|message| message.id()),
        Some("state-strip-not-feeding")
    );
    assert!(shown.output.strip_shown);
    assert!(shown.texture.is_some());
    assert!(is_neutral(
        &shown.uploaded.expect("no picture was uploaded")
    ));
    assert_eq!(
        window.feed().observer().sent(),
        0,
        "a frame was handed over"
    );
}

#[test]
fn the_row_goes_when_a_start_succeeds() {
    let (mut window, shown) = not_connected();
    assert_eq!(shown.output.view.row, Row::NotFeeding);
    // Frame 1's pass starts the transport, which succeeds: the neutral
    // frame goes first, then frame 2 covered.
    window.send(1, 0);
    window.send(2, 100);
    window.wait(|view| {
        view.status.is_some_and(|status| {
            status.transport_start.is_none() && status.composed == Some(PolicyOutput::Covered)
        })
    });
    let shown = window.pass();
    assert_eq!(
        shown.output.view.row,
        Row::FaceCovered,
        "{:?}",
        shown.output
    );
    assert_eq!(shown.policy, Some(PolicyOutput::Covered));
}

/// Over `a_failed_transport_start_shows_not_connected_with_the_picture`,
/// which sees the row only with the start-up frame: the row stands, with
/// each delivered frame's covered picture, while every start keeps failing.
/// Over `the_row_goes_when_a_start_succeeds`: the row goes when a failure
/// that stood over several starts clears. The camera script sets the
/// failure on the output thread before its first start, so no start can
/// succeed first; the file's `start` and `send` wait for the driver to take
/// a frame, which never happens while every start fails, so they are not
/// used until the failure clears.
#[test]
fn the_not_connected_row_stands_over_delivered_frames() {
    let (hand, drivers) = mpsc::channel();
    let hand = std::sync::Mutex::new(Some(hand));
    let mut window = window_of(
        move |_| {
            let hand = hand.lock().unwrap().take();
            Setup {
                camera: Box::new(move |camera| {
                    let driver = camera.driver();
                    driver.set_present(true);
                    driver.set_start_fails(Some(OUTPUT_RETRY));
                    if let Some(hand) = hand {
                        hand.send(driver).unwrap();
                    }
                }),
                ..Setup::default()
            }
        },
        FaceLostSetting::StrongBlur,
    );
    window.pass();
    window.wait(|view| view.phase == Phase::Running && view.generation == 1);
    window.pass();
    assert_eq!(window.preview.reader_generation(), Some(1));
    let feed = window
        .feeds
        .recv_timeout(GUARD)
        .expect("no loop was started");
    window.taken.push(feed);
    let driver = drivers.recv_timeout(GUARD).expect("no driver was handed");

    for (n, millis) in [(1, 0), (2, 100), (3, 200)] {
        let noted = window
            .keeper()
            .view()
            .status
            .map_or(0, |s| s.composed_frames);
        window.feed().deliver(n, millis);
        window.wait(|view| {
            view.status.is_some_and(|status| {
                status.composed_frames > noted
                    && status.composed == Some(PolicyOutput::Covered)
                    && status.transport_start == Some(OUTPUT_RETRY)
            })
        });
        let shown = window.pass();
        let view = &shown.output.view;
        assert_eq!(view.row, Row::NotFeeding, "frame {n}: {:?}", shown.output);
        assert_eq!(view.tone, Tone::Warning, "frame {n}");
        assert!(matches!(view.picture, Picture::Preview { .. }), "frame {n}");
        assert_eq!(
            view.strip().map(|message| message.id()),
            Some("state-strip-not-feeding"),
            "frame {n}"
        );
        assert!(shown.output.strip_shown, "frame {n}");
        let pixels = shown
            .uploaded
            .unwrap_or_else(|| panic!("frame {n}: no picture was uploaded"));
        assert!(!is_neutral(&pixels), "frame {n}: the neutral frame");
        let bare = bare_in(&pixels, n);
        assert!(bare > 0, "frame {n}: not this frame's picture");
        assert!(
            bare < (WIDTH * HEIGHT) as usize,
            "frame {n}: nothing covered"
        );
        assert_eq!(
            window.feed().observer().sent(),
            0,
            "frame {n}: a frame was handed over"
        );
        // The start-up pass tried once; each delivered frame's pass tries
        // again.
        assert_eq!(
            driver.start_tries(),
            1 + u64::from(n),
            "frame {n}: starts tried"
        );
    }

    // Two sends: the next pass's start succeeds and a covered frame is
    // published after it (the order, neutral first, is pinned by
    // `the_row_goes_when_a_start_succeeds`).
    driver.set_start_fails(None);
    window.send(4, 300);
    window.send(5, 400);
    window.wait(|view| {
        view.status.is_some_and(|status| {
            status.transport_start.is_none() && status.published == Some(PolicyOutput::Covered)
        })
    });
    let shown = window.pass();
    assert_eq!(
        shown.output.view.row,
        Row::FaceCovered,
        "{:?}",
        shown.output
    );
    assert_eq!(shown.policy, Some(PolicyOutput::Covered));
    let pixels = shown.uploaded.expect("no picture was uploaded");
    assert!(!is_neutral(&pixels), "the neutral frame");
    let bare = bare_in(&pixels, 5);
    assert!(bare > 0, "not frame 5's picture");
    assert!(bare < (WIDTH * HEIGHT) as usize, "nothing covered");
}

/// A source whose every start fails with its error and opens nothing.
struct FailingSource(StageError);

impl LoopSource for FailingSource {
    fn start(&mut self, _settings: Settings) -> Result<Started, StageError> {
        Err(self.0)
    }
}

#[test]
fn a_start_that_fails_on_a_busy_camera_shows_the_camera_row_without_a_picture() {
    let busy = StageError::capture(CaptureErrorKind::Busy);
    let (_, feeds) = mpsc::channel();
    let mut window = window_on(
        Box::new(FailingSource(busy)),
        feeds,
        FaceLostSetting::StrongBlur,
    );
    window.pass();
    window.wait(|view| view.phase == Phase::Idle && view.start_error.is_some());
    let shown = window.pass();
    let view = &shown.output.view;
    assert_eq!(view.row, Row::CameraCannotOpen, "{:?}", shown.output);
    assert_eq!(view.tone, Tone::Warning);
    assert!(matches!(view.picture, Picture::Nothing { .. }));
    assert_eq!(
        view.strip().map(|message| message.id()),
        Some("state-strip-cannot-open-camera")
    );
    assert!(shown.output.strip_shown);
    assert_eq!(shown.texture, None);
}

#[test]
fn a_running_loop_on_a_busy_camera_shows_the_camera_row_over_the_neutral_picture() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.fail(StageError::capture(CaptureErrorKind::Busy));
    window.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing == Some(CaptureErrorKind::Busy))
    });
    let shown = window.pass();
    let view = &shown.output.view;
    assert_eq!(view.row, Row::CameraCannotOpen, "{:?}", shown.output);
    assert!(matches!(view.picture, Picture::Preview { .. }));
    assert_eq!(
        view.strip().map(|message| message.id()),
        Some("state-strip-cannot-open-camera")
    );
    assert_eq!(shown.policy, Some(PolicyOutput::Neutral));
}

#[test]
fn a_running_loop_on_a_silent_camera_shows_its_strip_over_the_neutral_picture() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.fail(StageError::capture(CaptureErrorKind::Other));
    window.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing == Some(CaptureErrorKind::Other))
    });
    let shown = window.pass();
    let view = &shown.output.view;
    assert_eq!(view.row, Row::CameraCannotOpen, "{:?}", shown.output);
    assert!(matches!(view.picture, Picture::Preview { .. }));
    assert_eq!(
        view.strip().map(|message| message.id()),
        Some("state-strip-camera-silent")
    );
    assert!(shown.output.strip_shown);
    assert_eq!(shown.policy, Some(PolicyOutput::Neutral));
}

#[test]
fn a_running_loop_whose_pictures_have_no_crop_shows_the_silent_strip() {
    let mut window = window(script(|_| one(face_a())), FaceLostSetting::StrongBlur);
    window.start(1);
    window.fail(StageError::capture(CaptureErrorKind::FormatNotOffered));
    window.wait(|view| {
        view.status.is_some_and(|status| {
            status.capture_standing == Some(CaptureErrorKind::FormatNotOffered)
        })
    });
    let shown = window.pass();
    let view = &shown.output.view;
    assert_eq!(view.row, Row::CameraCannotOpen, "{:?}", shown.output);
    assert!(matches!(view.picture, Picture::Preview { .. }));
    assert_eq!(
        view.strip().map(|message| message.id()),
        Some("state-strip-camera-silent")
    );
    assert!(shown.output.strip_shown);
    assert_eq!(shown.policy, Some(PolicyOutput::Neutral));
}

/// A capture timeout short enough that the loop's pause after a capture
/// error retrying cannot fix (`Restart`) ends well inside `GUARD` (5 s), so
/// a frame delivered meanwhile is read within it; and long enough that
/// `fail()`'s wait, which looks every 100 ms (`TICK`), sees the error in
/// `status.capture` before a capture timeout replaces it there (the 50 ms
/// of `WATCHDOG` would let a timeout overwrite it first). The output limit
/// stays `PACED`'s, so no watchdog frame comes within the guard.
const SHORT_PAUSE: Limits = Limits {
    capture_timeout: Duration::from_secs(1),
    output_limit: Duration::from_secs(60),
};

/// The good frame clears the standing kind through the status path. The
/// error reset the policy, so that first frame may compose neutral and read
/// 준비 중: only the camera row's leaving is asserted.
#[test]
fn a_good_frame_after_a_format_error_clears_the_camera_row() {
    let mut window = window_of(
        |_| Setup {
            limits: SHORT_PAUSE,
            ..Setup::default()
        },
        FaceLostSetting::StrongBlur,
    );
    window.start(1);
    window.fail(StageError::capture(CaptureErrorKind::FormatNotOffered));
    let shown = window.pass();
    let view = &shown.output.view;
    assert_eq!(view.row, Row::CameraCannotOpen, "{:?}", shown.output);
    assert_eq!(
        view.strip().map(|message| message.id()),
        Some("state-strip-camera-silent")
    );
    window.send(2, 100);
    window.wait(|view| {
        view.status
            .is_some_and(|status| status.capture_standing.is_none())
    });
    let shown = window.pass();
    assert_ne!(
        shown.output.view.row,
        Row::CameraCannotOpen,
        "{:?}",
        shown.output
    );
}
