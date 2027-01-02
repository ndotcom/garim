// SPDX-License-Identifier: GPL-3.0-or-later
//! The host through the fake backend: every child is `child::run_until` on
//! threads over in-memory seams, with the test's clock. No sleep: a
//! timeout happens when the test moves the clock, and the tests wait on
//! the fakes' own conditions. A test that would hang on a wrong
//! implementation says so; nextest's timeout is then the oracle. Every
//! test joins the children's threads it made.

use std::num::{NonZeroU8, NonZeroU32};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, CaptureTime, FrameBuffer, FrameSize, PixelFormat, StageError};

use super::*;
use crate::capture::{Capture, CaptureRequest, ReopenCause, WhenGone};
use crate::convert::Layout;
use crate::fake::FakePicture;
use crate::process::fake::{
    Call, FAKE_LOG_CODE, FAKE_TERMINATED, FakeBackend, FakeChild, FakeClock, FakeListing,
    FakeSystem, Script,
};
use crate::process::policy::{Answer, LookUp};
use crate::process::records::{ChildState, Record};
use crate::process::ring::{Writer, start_value};
use crate::process::seams::{Exited, Notify};

const LONG: Duration = Duration::from_secs(3600);
const READY: Duration = Duration::from_secs(15);
const ROOMY: usize = 64;

type Camera = ProcessCamera<FakeBackend>;

fn size() -> FrameSize {
    FrameSize::new(4, 2).unwrap()
}

fn request(when_gone: WhenGone) -> CaptureRequest {
    CaptureRequest {
        output_size: size(),
        fps: NonZeroU32::MIN,
        consumers: NonZeroU8::MIN,
        when_gone,
    }
}

fn kind(error: StageError) -> CaptureErrorKind {
    match error.stage {
        garim_core::Stage::Capture(kind) => kind,
        _ => CaptureErrorKind::Other,
    }
}

/// A capture over a fake backend and listing on a hand-moved clock.
struct Rig {
    clock: FakeClock,
    backend: FakeBackend,
    listing: FakeListing,
    capture: ProcessCapture<FakeBackend, FakeListing>,
}

impl Rig {
    fn new() -> Rig {
        Rig::with(ROOMY)
    }

    fn with(records_to_host: usize) -> Rig {
        let clock = FakeClock::new(Duration::from_secs(100));
        let backend = FakeBackend::new(&clock, records_to_host);
        let listing = FakeListing::new();
        let capture =
            ProcessCapture::new(backend.clone(), listing.clone(), clock.as_clock(), READY);
        Rig {
            clock,
            backend,
            listing,
            capture,
        }
    }

    fn open_with(&self, when_gone: WhenGone) -> Result<(Camera, Vec<FrameReceiver>), StageError> {
        self.capture.open(&FakeSystem::device(), request(when_gone))
    }

    fn open(&self) -> (Camera, Vec<FrameReceiver>) {
        self.open_with(WhenGone::NotFound).unwrap()
    }

    fn reopener(&self, camera: &Camera) -> Reopener {
        self.capture.reopener(camera).unwrap()
    }

    /// Child `n` captures a marker picture now.
    fn deliver(&self, n: usize) {
        let picture = FakePicture::marker(Layout::Bgra, size());
        self.backend
            .child(n)
            .system
            .deliver(&picture.picture(), self.clock.now());
    }

    /// Ends `camera` in haste, waits for `Ended`, and joins every child.
    fn finish(&self, camera: Camera) {
        let start = Instant::now();
        let mut ending = Box::new(camera).end(Haste::Leaving, start);
        for child in self.backend.children() {
            child.release();
        }
        assert!(matches!(settled(&mut *ending, start), EndState::Ended(_)));
        self.backend.join_children();
    }
}

/// Polls `ending` at `now` until it is no longer `Ending`.
fn settled(ending: &mut dyn Ending, now: Instant) -> EndState {
    loop {
        match ending.state(now) {
            EndState::Ending => thread::yield_now(),
            other => return other,
        }
    }
}

/// Polls `ending` at `now` until it is `Ended`.
fn ended(ending: &mut dyn Ending, now: Instant) -> How {
    loop {
        match ending.state(now) {
            EndState::Ended(how) => return how,
            _ => thread::yield_now(),
        }
    }
}

/// The next frame or error, waiting as long as it takes.
fn next(receivers: &mut [FrameReceiver]) -> Result<garim_core::CaptureGeneration, StageError> {
    receivers[0]
        .next_frame(LONG)
        .map(|frame| frame.frame().generation())
}

/// What a silent receiver is told now (the policy's hook).
fn silence(receivers: &mut [FrameReceiver]) -> CaptureErrorKind {
    kind(receivers[0].next_frame(Duration::ZERO).unwrap_err())
}

/// Publishes one frame into child `child`'s ring as its child would,
/// stamped `time`; `notify` says whether the frame signal is given.
fn write_frame(child: &FakeChild, n_before: u64, time: CaptureTime, notify: bool) {
    let words = child.region.words();
    let mut writer = Writer::new(words, size(), start_value(words).unwrap()).unwrap();
    let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, time);
    for _ in 0..n_before {
        assert!(writer.publish(&frame, 1, || {}));
    }
    let mut signal = child.notify.clone();
    assert!(writer.publish(&frame, 1, || {
        if notify {
            signal.frame();
        }
    }));
}

// ---- Open and stream ----------------------------------------------------

#[test]
fn open_returns_when_the_child_says_opened() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let child = rig.backend.child(0);
    assert_eq!(child.system.opens(), 1);
    assert_eq!(child.system.opened_device(), Some(FakeSystem::device()));
    assert_eq!(rig.backend.book().calls().first(), Some(&Call::Attach));
    rig.finish(camera);
}

#[test]
fn open_fails_with_the_childs_kind() {
    let rig = Rig::new();
    let busy = StageError::capture(CaptureErrorKind::Busy);
    rig.backend.script([Script::FailsOpen(busy)]);
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::Busy);
    let child = rig.backend.child(0);
    assert_eq!(child.process.wait_code(), FAKE_TERMINATED);
    rig.backend.join_children();
}

/// Hangs if the ready bound were read from anything but the clock.
#[test]
fn open_times_out_at_the_ready_bound_and_terminates() {
    let rig = Rig::new();
    rig.backend.script([Script::NeverOpens]);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_with(WhenGone::NotFound).map(|_| ()));
        let child = rig.backend.child(0);
        child.system.wait_opens(1);
        child.host.wait_waits(1);
        rig.clock.advance(READY);
        let error = opening.join().unwrap().unwrap_err();
        assert_eq!(kind(error), CaptureErrorKind::Timeout);
        assert!(child.process.terminated() >= 1);
    });
    rig.backend.join_children();
}

#[test]
fn a_full_channel_at_open_is_process_not_started() {
    let rig = Rig::new();
    rig.backend.script([Script::FullChannel]);
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    assert!(rig.backend.child(0).process.terminated() >= 1);
    rig.backend.join_children();
}

#[test]
fn a_failed_start_is_process_not_started() {
    let rig = Rig::new();
    rig.backend.script([Script::FailsStart]);
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    assert!(rig.backend.children().is_empty());
    // The gate was given back: the next open starts.
    let (camera, _receivers) = rig.open();
    rig.finish(camera);
}

#[test]
fn an_id_too_long_or_an_odd_width_starts_nothing() {
    let rig = Rig::new();
    let long = DeviceId("x".repeat(449));
    let error = rig
        .capture
        .open(&long, request(WhenGone::NotFound))
        .unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::NotFound);
    let odd = CaptureRequest {
        output_size: FrameSize::new(3, 2).unwrap(),
        ..request(WhenGone::NotFound)
    };
    let error = rig.capture.open(&FakeSystem::device(), odd).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::Other);
    assert_eq!(rig.backend.starts(), 0);
}

#[test]
fn frames_reach_the_receiver_with_their_capture_time() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    for step in [5, 7] {
        rig.clock.advance(Duration::from_millis(step));
        rig.deliver(0);
        let frame = receivers[0].next_frame(LONG).unwrap();
        assert_eq!(frame.frame().time(), rig.clock.now());
        let (bytes, _) = frame.frame().plane();
        assert!(
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .all(|pixel| *pixel == [0x11, 0x22, 0x33, 0xFF])
        );
    }
    rig.finish(camera);
}

#[test]
fn a_frame_signal_and_a_frame_record_are_taken_the_same() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    let child = rig.backend.child(0);
    // Windows' form: the wake's frame signal.
    write_frame(&child, 0, rig.clock.now(), true);
    assert!(next(&mut receivers).is_ok());
    // macOS' form: a `FramePublished` record on the channel, no signal.
    rig.clock.advance(Duration::from_millis(1));
    let words = child.region.words();
    let mut writer = Writer::new(words, size(), start_value(words).unwrap()).unwrap();
    let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, rig.clock.now());
    assert!(writer.publish(&frame, 1, || {}));
    assert!(writer.publish(&frame, 1, || {}));
    assert_eq!(
        child.send(&Record::FramePublished),
        crate::process::seams::Put::Done
    );
    assert!(next(&mut receivers).is_ok());
    rig.finish(camera);
}

/// Acts as a child that never opened its camera: once the host waits
/// for `Opened`, a frame is published with its signal, which the host's
/// wake (reporting frames before records) gives the open's wait; only
/// then is `Opened` sent.
fn frame_during_the_open_wait(rig: &Rig, n: usize) {
    let child = rig.backend.child(n);
    child.system.wait_opens(1);
    child.host.wait_waits(1);
    let given = child.host.given();
    write_frame(&child, 0, rig.clock.now(), true);
    while child.host.given() == given {
        thread::yield_now();
    }
    assert_eq!(
        child.send(&Record::Opened { size: size() }),
        crate::process::seams::Put::Done
    );
}

/// A frame signal the open's wait took is not lost: the frame is handed on
/// (the child signals no second time while its first is not looked at).
/// Hangs on a reader that waits for the next signal first.
#[test]
fn a_frame_signal_taken_during_the_open_wait_is_not_lost() {
    // The first open.
    let rig = Rig::new();
    rig.backend.frames_before_records();
    rig.backend.script([Script::NeverOpens]);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open());
        frame_during_the_open_wait(&rig, 0);
        let (camera, mut receivers) = opening.join().unwrap();
        assert!(next(&mut receivers).is_ok());
        rig.finish(camera);
    });
    // A reopen's.
    let rig = Rig::new();
    rig.backend.frames_before_records();
    rig.backend.script([Script::Opens, Script::NeverOpens]);
    let (camera, mut receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    frame_during_the_open_wait(&rig, 1);
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Opened), 1);
    let first = next(&mut receivers);
    assert!(first.is_ok() || next(&mut receivers).is_ok());
    rig.finish(camera);
}

#[test]
fn a_new_epoch_is_a_new_generation_without_an_error() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.deliver(0);
    let first = next(&mut receivers).unwrap();
    // The child's camera starts a new generation; its timeout is not sent.
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Timeout));
    rig.deliver(0);
    let second = next(&mut receivers).unwrap();
    assert_ne!(first, second);
    rig.finish(camera);
}

#[test]
fn a_child_that_dies_mid_stream_fails_the_stream_and_starts_nothing() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    let child = rig.backend.child(0);
    child
        .system
        .fail(StageError::capture(CaptureErrorKind::NotFound));
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::NotFound
    );
    let book = rig.backend.book();
    book.wait_count(&Call::Lost(CaptureErrorKind::NotFound), 1);
    // It exits by itself (4) or is terminated first, whichever comes first.
    assert!(matches!(child.process.wait_code(), 4 | FAKE_TERMINATED));
    assert_eq!(rig.backend.starts(), 1);
    rig.finish(camera);
}

#[test]
fn a_dead_childs_reader_does_not_spin() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert!(next(&mut receivers).is_err());
    let book = rig.backend.book();
    book.set_gone(true);
    // Wait until the thread has given the child up and its watch is gone.
    while !camera.shared.unexited().is_empty() || camera.shared.lock().waker.is_some() {
        thread::yield_now();
    }
    let waits = &camera.shared.idle_waits;
    while waits.load(Ordering::SeqCst) == 0 {
        thread::yield_now();
    }
    let before = waits.load(Ordering::SeqCst);
    for _ in 0..10_000 {
        thread::yield_now();
    }
    // A spinning thread would count thousands; a bounded one at most one
    // more if a turn of 100 ms passed meanwhile.
    assert!(waits.load(Ordering::SeqCst) <= before + 1);
    rig.finish(camera);
}

#[test]
fn a_silent_child_gives_timeout() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    rig.finish(camera);
}

#[test]
fn a_malformed_slot_fails_the_stream_and_terminates_the_child() {
    for late in [true, false] {
        let rig = Rig::new();
        let (camera, mut receivers) = rig.open();
        let child = rig.backend.child(0);
        if late {
            // A time later than the host's clock.
            let late = rig.clock.now().as_duration() + Duration::from_secs(1);
            write_frame(&child, 0, CaptureTime::from_duration(late), true);
        } else {
            // A time before the last frame's.
            rig.deliver(0);
            assert!(next(&mut receivers).is_ok());
            let earlier = CaptureTime::from_duration(Duration::from_secs(1));
            write_frame(&child, 0, earlier, true);
        }
        assert_eq!(
            kind(next(&mut receivers).unwrap_err()),
            CaptureErrorKind::Other
        );
        assert_eq!(child.process.wait_code(), FAKE_TERMINATED);
        rig.finish(camera);
    }
}

#[test]
fn a_child_that_dies_before_its_first_record_fails_the_open() {
    let rig = Rig::new();
    rig.backend.script([Script::DiesAtOnce]);
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::Other);
    rig.backend.join_children();
}

#[test]
fn state_and_log_records_reach_the_policy_and_the_limiter() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let child = rig.backend.child(0);
    child.logger().unwrap().log(FAKE_LOG_CODE, [1, 2, 3]);
    child.states().unwrap().report(ChildState::InterruptedBegan);
    rig.backend
        .book()
        .wait_count(&Call::State(ChildState::InterruptedBegan), 1);
    rig.finish(camera);
}

/// Opens with two receivers.
fn open_two(rig: &Rig) -> (Camera, Vec<FrameReceiver>) {
    let mut asked = request(WhenGone::NotFound);
    asked.consumers = NonZeroU8::new(2).unwrap();
    rig.capture.open(&FakeSystem::device(), asked).unwrap()
}

/// Child 0's frame, written into its ring now and taken by `receivers`:
/// its generation, once the publisher has counted it.
fn a_frame_looked_at(rig: &Rig, receivers: &mut [FrameReceiver]) -> garim_core::CaptureGeneration {
    rig.clock.advance(Duration::from_millis(1));
    write_frame(&rig.backend.child(0), 0, rig.clock.now(), true);
    let generation = next(receivers).unwrap();
    assert_eq!(
        receivers[1].next_frame(LONG).unwrap().frame().generation(),
        generation
    );
    let book = rig.backend.book();
    let mut looks = 0_u32;
    while !book.delivering() {
        looks += 1;
        assert!(looks < 10_000_000, "the handed frame was never counted");
        thread::yield_now();
    }
    generation
}

/// Waits until the publisher has put out `count` errors; fails when it
/// does not within a bounded number of looks.
fn until_failed(rig: &Rig, count: u64) {
    let book = rig.backend.book();
    let mut looks = 0_u32;
    while book.counts_now().1 < count {
        looks += 1;
        assert!(looks < 10_000_000, "the error was never published");
        thread::yield_now();
    }
}

/// Both receivers' next look, without waiting.
fn looks(receivers: &mut [FrameReceiver]) -> Vec<Option<CaptureErrorKind>> {
    receivers
        .iter_mut()
        .map(|receiver| receiver.next_frame(Duration::ZERO).err().map(kind))
        .collect()
}

/// As in process (`macos/session.rs`), an interruption fails every
/// mailbox at once and the next frame starts a new generation; it is no
/// loss: the policy stores no kind, so a later silence is a plain timeout.
#[test]
fn an_interruption_reported_by_the_child_is_busy_in_every_mailbox_and_a_new_generation() {
    let rig = Rig::new();
    let (camera, mut receivers) = open_two(&rig);
    let first = a_frame_looked_at(&rig, &mut receivers);
    let book = rig.backend.book();
    let before = book.counts_now().1;
    rig.backend
        .child(0)
        .states()
        .unwrap()
        .report(ChildState::InterruptedBegan);
    book.wait_count(&Call::State(ChildState::InterruptedBegan), 1);
    until_failed(&rig, before + 1);
    let busy = Some(CaptureErrorKind::Busy);
    assert_eq!(looks(&mut receivers), [busy, busy]);
    assert!(
        !book
            .calls()
            .iter()
            .any(|call| matches!(call, Call::Lost(_)))
    );
    assert_ne!(silence(&mut receivers), CaptureErrorKind::Busy);
    let second = a_frame_looked_at(&rig, &mut receivers);
    assert_ne!(first, second);
    rig.finish(camera);
}

/// The policy hears of the interruption before the receivers do, as a
/// loss is told (`publish_loss`). Kept beside the frame-in-the-ring row,
/// which asserts the same count: this one pins the order with no frame
/// involved.
#[test]
fn an_interruption_tells_the_policy_before_the_error_is_published() {
    let rig = Rig::new();
    let (camera, mut receivers) = open_two(&rig);
    a_frame_looked_at(&rig, &mut receivers);
    let book = rig.backend.book();
    let before = book.counts_now().1;
    rig.backend
        .child(0)
        .states()
        .unwrap()
        .report(ChildState::InterruptedBegan);
    until_failed(&rig, before + 1);
    assert_eq!(
        book.failed_at(&Call::State(ChildState::InterruptedBegan)),
        Some(before)
    );
    rig.finish(camera);
}

/// A frame already in the ring when the state's record is read goes out
/// first, in the old generation, and the policy sees it counted.
#[test]
fn a_frame_in_the_ring_at_an_interruption_is_counted_before_the_policy_is_told() {
    let rig = Rig::new();
    let (camera, mut receivers) = open_two(&rig);
    let first = a_frame_looked_at(&rig, &mut receivers);
    let book = rig.backend.book();
    let (published, failed) = book.counts_now();
    let child = rig.backend.child(0);
    // Frame N with no signal: only the state's record wakes the reader,
    // so one turn finds both.
    rig.clock.advance(Duration::from_millis(1));
    write_frame(&child, 0, rig.clock.now(), false);
    child.states().unwrap().report(ChildState::InterruptedBegan);
    until_failed(&rig, failed + 1);
    let state = Call::State(ChildState::InterruptedBegan);
    assert_eq!(book.published_at(&state), Some(published + 1));
    assert_eq!(book.failed_at(&state), Some(failed));
    let busy = Some(CaptureErrorKind::Busy);
    assert_eq!(looks(&mut receivers), [busy, busy]);
    let second = a_frame_looked_at(&rig, &mut receivers);
    assert_ne!(first, second);
    rig.finish(camera);
}

/// A malformed ring found at the interruption loses the child: the loss
/// alone is published, and the state does not reach the policy.
#[test]
fn a_malformed_ring_at_an_interruption_is_a_loss_not_busy() {
    let rig = Rig::new();
    let (camera, mut receivers) = open_two(&rig);
    a_frame_looked_at(&rig, &mut receivers);
    let book = rig.backend.book();
    let failed = book.counts_now().1;
    let child = rig.backend.child(0);
    // A time before the last frame's, with no signal.
    let earlier = CaptureTime::from_duration(Duration::from_secs(1));
    write_frame(&child, 0, earlier, false);
    child.states().unwrap().report(ChildState::InterruptedBegan);
    book.wait_count(&Call::Lost(CaptureErrorKind::Other), 1);
    until_failed(&rig, failed + 1);
    let other = Some(CaptureErrorKind::Other);
    assert_eq!(looks(&mut receivers), [other, other]);
    assert!(
        !book
            .calls()
            .iter()
            .any(|call| matches!(call, Call::State(_)))
    );
    assert_eq!(book.counts_now().1, failed + 1);
    assert_eq!(child.process.wait_code(), FAKE_TERMINATED);
    rig.finish(camera);
}

/// Only an interruption's beginning is published. An `InterruptedBegan`
/// reported last shows, by the errors out at its `state`, that none of the
/// others put one out.
#[test]
fn other_states_publish_nothing() {
    let rig = Rig::new();
    let (camera, mut receivers) = open_two(&rig);
    a_frame_looked_at(&rig, &mut receivers);
    let book = rig.backend.book();
    let failed = book.counts_now().1;
    let others = [
        ChildState::DeliveringStalled,
        ChildState::InterruptedEnded,
        ChildState::Disconnected,
        ChildState::RuntimeError,
    ];
    let states = rig.backend.child(0).states().unwrap();
    for what in others.into_iter().chain([ChildState::InterruptedBegan]) {
        states.report(what);
    }
    book.wait_count(&Call::State(ChildState::InterruptedBegan), 1);
    for what in others {
        assert_eq!(book.failed_at(&Call::State(what)), Some(failed), "{what:?}");
    }
    assert_eq!(
        book.failed_at(&Call::State(ChildState::InterruptedBegan)),
        Some(failed)
    );
    rig.finish(camera);
}

/// A child that reports a state before it says `Opened` (no stream yet).
fn state_during_the_open_wait(rig: &Rig, n: usize) {
    let child = rig.backend.child(n);
    child.system.wait_opens(1);
    child.host.wait_waits(1);
    child.states().unwrap().report(ChildState::InterruptedBegan);
    rig.backend
        .book()
        .wait_count(&Call::State(ChildState::InterruptedBegan), 1);
    assert_eq!(
        child.send(&Record::Opened { size: size() }),
        crate::process::seams::Put::Done
    );
}

/// While the host waits for `Opened` there is no stream to interrupt: the
/// state reaches the policy and nothing is published, at the first open
/// and at a reopen's.
#[test]
fn a_state_before_opened_publishes_nothing() {
    // The first open.
    let rig = Rig::new();
    rig.backend.script([Script::NeverOpens]);
    thread::scope(|scope| {
        let opening = scope.spawn(|| open_two(&rig));
        state_during_the_open_wait(&rig, 0);
        let (camera, mut receivers) = opening.join().unwrap();
        let timeout = Some(CaptureErrorKind::Timeout);
        assert_eq!(looks(&mut receivers), [timeout, timeout]);
        assert_eq!(rig.backend.book().counts_now().1, 0);
        rig.finish(camera);
    });
    // A reopen's.
    let rig = Rig::new();
    rig.backend.script([Script::Opens, Script::NeverOpens]);
    let (camera, mut receivers) = open_two(&rig);
    let book = rig.backend.book();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    state_during_the_open_wait(&rig, 1);
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    let acted = book.failed_at(&Call::Acted).unwrap();
    assert_eq!(
        book.failed_at(&Call::State(ChildState::InterruptedBegan)),
        Some(acted)
    );
    assert_eq!(book.counts_now().1, acted);
    let timeout = Some(CaptureErrorKind::Timeout);
    assert_eq!(looks(&mut receivers), [timeout, timeout]);
    rig.finish(camera);
}

/// 40 log records and a state record arrive at once: one wake is given,
/// the first 32 are taken, and the rest are taken on the next turn with
/// no further wake (a reader that waits again between them is given a
/// second one by the level-triggered fake wake).
#[test]
fn records_drained_per_wake_are_bounded_and_the_rest_are_taken_without_a_new_wake() {
    let rig = Rig::new();
    // The reader first looks without waiting; the burst comes once it has
    // entered a wait (counted on its own thread, not the open's).
    let entered = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let counting = Arc::clone(&entered);
    rig.backend.on_next_wake_entry(Box::new(move || {
        if thread::current().name() == Some("garim-capture-ring") {
            counting.fetch_add(1, Ordering::SeqCst);
        }
    }));
    let (camera, _receivers) = rig.open();
    let child = rig.backend.child(0);
    while entered.load(Ordering::SeqCst) == 0 {
        thread::yield_now();
    }
    let given = child.host.given();
    let mut burst = Vec::new();
    for n in 0..40 {
        let line = Record::Log {
            code: FAKE_LOG_CODE,
            numbers: [n, 0, 0],
        };
        burst.extend_from_slice(&line.encode());
    }
    let last = Record::State {
        what: ChildState::InterruptedEnded,
    };
    burst.extend_from_slice(&last.encode());
    assert_eq!(child.send_burst(&burst), crate::process::seams::Put::Done);
    rig.backend
        .book()
        .wait_count(&Call::State(ChildState::InterruptedEnded), 1);
    assert_eq!(child.host.given(), given + 1);
    rig.finish(camera);
}

#[test]
fn a_flood_of_log_records_is_limited_and_counted() {
    let rig = Rig::new();
    let backend = rig.backend.clone();
    let mut limiter = Limiter::default();
    let at = |millis| CaptureTime::from_duration(Duration::from_millis(millis));
    for _ in 0..25 {
        limiter.log(&backend, FAKE_LOG_CODE, [0; 3], at(0));
    }
    assert_eq!(limiter.dropped(), 5);
    // The next second allows lines again, and the count is told.
    limiter.log(&backend, FAKE_LOG_CODE, [0; 3], at(1000));
    assert_eq!(limiter.dropped(), 0);
}

// ---- Gate and ending ------------------------------------------------------

#[test]
fn a_second_open_before_the_first_child_exited_is_process_not_started() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    assert_eq!(rig.backend.starts(), 1);
    rig.finish(camera);
}

#[test]
fn two_opens_at_once_start_one_child() {
    let rig = Rig::new();
    rig.backend.hold_starts();
    thread::scope(|scope| {
        let first = scope.spawn(|| rig.open_with(WhenGone::NotFound));
        rig.backend.wait_starts(1);
        let error = rig.open_with(WhenGone::NotFound).unwrap_err();
        assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
        rig.backend.open_starts();
        let (camera, _receivers) = first.join().unwrap().unwrap();
        assert_eq!(rig.backend.starts(), 1);
        rig.finish(camera);
    });
}

#[test]
fn an_open_during_a_reopens_start_is_process_not_started() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    rig.backend.hold_starts();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    rig.backend.wait_starts(2);
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    rig.backend.open_starts();
    rig.finish(camera);
}

#[test]
fn a_dropped_ending_keeps_the_gate_shut() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    drop(Box::new(camera).end(Haste::Ordinary, Instant::now()));
    // Only asked, never terminated: refused at once (no clock moves).
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    rig.backend.join_children();
}

#[test]
fn ended_by_itself_within_the_ask_bound() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ended(&mut *ending, start), How::ByItself);
    assert_eq!(rig.backend.child(0).process.terminated(), 0);
    rig.backend.join_children();
}

#[test]
fn an_ordinary_end_does_not_terminate_before_the_ask_bound() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    wait_finished(&shared);
    let just_before = start + END_ASK_BOUND - Duration::from_nanos(1);
    assert_eq!(ending.state(just_before), EndState::Ending);
    assert_eq!(rig.backend.child(0).process.terminated(), 0);
    finish_ending(&rig, &mut *ending, start);
}

#[test]
fn terminate_is_called_at_the_ask_bound() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let child = rig.backend.child(0);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ending.state(start), EndState::Ending);
    assert_eq!(child.process.terminated(), 0);
    assert_eq!(ending.state(start + END_ASK_BOUND), EndState::Ending);
    assert_eq!(child.process.terminated(), 1);
    // Once: a later look does not terminate it again.
    assert_eq!(ending.state(start + END_ASK_BOUND), EndState::Ending);
    assert_eq!(child.process.terminated(), 1);
    child.release();
    assert_eq!(ended(&mut *ending, start + END_ASK_BOUND), How::Terminated);
    rig.backend.join_children();
}

#[test]
fn leaving_terminates_at_once() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let child = rig.backend.child(0);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Leaving, start);
    assert_eq!(ending.state(start), EndState::Ending);
    assert_eq!(child.process.terminated(), 1);
    assert_eq!(
        ending.state(start + Duration::from_secs(3)),
        EndState::NotEnded
    );
    child.release();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

#[test]
fn not_ended_at_the_final_bound_then_ended() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    let late = start + END_FINAL_BOUND;
    assert_eq!(ending.state(late), EndState::NotEnded);
    rig.backend.child(0).release();
    assert_eq!(ended(&mut *ending, late), How::Terminated);
    rig.backend.join_children();
}

#[test]
fn a_child_that_cannot_be_ended_is_not_ended() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Leaving, start);
    for later in [3, 10, 60] {
        let at = start + Duration::from_secs(later);
        assert_eq!(ending.state(at), EndState::NotEnded);
    }
    rig.backend.child(0).release();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

/// Waits until the camera's reader thread has returned.
fn wait_finished(shared: &Shared<FakeBackend>) {
    let (finished, changed) = &shared.finished;
    let finished = finished.lock().unwrap_or_else(PoisonError::into_inner);
    drop(
        changed
            .wait_while(finished, |done| !*done)
            .unwrap_or_else(PoisonError::into_inner),
    );
}

/// Releases every child, waits for `Ended` and joins them.
fn finish_ending(rig: &Rig, ending: &mut dyn Ending, start: Instant) {
    for child in rig.backend.children() {
        child.release();
    }
    let late = start + END_ASK_BOUND;
    assert!(matches!(settled(ending, late), EndState::Ended(_)));
    rig.backend.join_children();
}

#[test]
fn a_dropped_camera_asks_and_terminates_without_waiting() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    let child = rig.backend.child(0);
    drop(camera);
    assert_eq!(child.process.terminated(), 1);
    assert!(shared.lock().closing);
    assert!(shared.lock().sender.is_none());
    wait_finished(&shared);
    rig.backend.join_children();
}

/// An open right after a drop: the drop terminated the child, which is
/// still going; the open waits for it (on the clock's bound) and starts.
#[test]
fn an_open_right_after_a_drop_waits_for_the_terminated_child_and_opens() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    drop(camera);
    let child = rig.backend.child(0);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_with(WhenGone::NotFound));
        while !child.process.is_waited() && !opening.is_finished() {
            thread::yield_now();
        }
        child.release();
        let (camera, _receivers) = opening.join().unwrap().unwrap();
        rig.finish(camera);
    });
}

#[test]
fn an_open_while_a_child_was_only_asked_refuses_at_once() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    let error = rig.open_with(WhenGone::NotFound).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    finish_ending(&rig, &mut *ending, start);
}

#[test]
fn an_open_whose_terminated_child_outlives_the_bound_refuses() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    drop(camera);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_with(WhenGone::NotFound).map(|_| ()));
        // The open's wait is on the gate's watch: move the clock past it
        // once the wait is entered (the watch's process counts on it).
        let child = rig.backend.child(0);
        while !child.process.is_waited() && !opening.is_finished() {
            thread::yield_now();
        }
        rig.clock.advance(END_FINAL_BOUND);
        let error = opening.join().unwrap().unwrap_err();
        assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    });
    rig.backend.join_children();
}

#[test]
fn two_waiting_opens_start_one_child() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    drop(camera);
    let child = rig.backend.child(0);
    thread::scope(|scope| {
        let opens: Vec<_> = (0..2)
            .map(|_| scope.spawn(|| rig.open_with(WhenGone::NotFound)))
            .collect();
        while child.process.waiters() < 2 {
            thread::yield_now();
        }
        child.release();
        let results: Vec<_> = opens.into_iter().map(|o| o.join().unwrap()).collect();
        assert_eq!(rig.backend.starts(), 2);
        let mut opened = results.into_iter().filter_map(Result::ok);
        let (camera, _receivers) = opened.next().unwrap();
        assert!(opened.next().is_none());
        rig.finish(camera);
    });
}

#[test]
fn a_terminate_by_any_holder_is_seen_by_the_gate() {
    // The drop terminates through the camera's own copy of the watch; the
    // gate's copy must see it, or the open below refuses at once.
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    drop(camera);
    let child = rig.backend.child(0);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_with(WhenGone::NotFound));
        while !child.process.is_waited() && !opening.is_finished() {
            thread::yield_now();
        }
        child.release();
        let opened = opening.join().unwrap();
        let (camera, _receivers) = opened.expect("the open waited for the terminated child");
        rig.finish(camera);
    });
}

#[test]
fn an_end_with_no_child_finishes_the_reader_thread() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert!(next(&mut receivers).is_err());
    rig.backend
        .book()
        .wait_count(&Call::Lost(CaptureErrorKind::Other), 1);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert!(matches!(settled(&mut *ending, start), EndState::Ended(_)));
    rig.backend.join_children();
}

#[test]
fn a_panic_between_start_and_record_terminates_the_child_and_keeps_the_gate_shut() {
    let rig = Rig::new();
    rig.backend.script([Script::PanicsBeforeRecord]);
    let opened = catch_unwind(AssertUnwindSafe(|| rig.open_with(WhenGone::NotFound)));
    assert!(opened.is_err());
    let child = rig.backend.child(0);
    assert_eq!(child.process.terminated(), 1);
    assert_eq!(rig.capture.gate.unexited_of(1).len(), 1);
    child.release();
    assert!(rig.capture.gate.unexited_of(1).is_empty());
    rig.backend.join_children();
}

#[test]
fn a_reader_thread_that_panicked_is_done_and_its_recorded_children_still_count() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    // The reopen's child: started, in the gate, then a panic.
    rig.backend.script([Script::PanicsBeforeRecord]);
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let child = rig.backend.child(1);
    let shared = Arc::clone(&camera.shared);
    while camera.thread.as_ref().is_some_and(|t| !t.is_finished()) {
        thread::yield_now();
    }
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ending.state(start), EndState::Ending);
    assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
    assert!(!shared.lock().watches.iter().any(|w| !w.has_exited()));
    child.release();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

#[test]
fn a_poisoned_lock_does_not_stop_an_end() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    let poisoned = thread::spawn(move || {
        let _held = shared.lock();
        panic!("poisons the camera's lock, as planned");
    })
    .join();
    assert!(poisoned.is_err());
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert!(matches!(settled(&mut *ending, start), EndState::Ended(_)));
    rig.backend.join_children();
}

/// Waits, by the counted spin, until the camera's reader thread has
/// returned.
fn spin_finished(shared: &Shared<FakeBackend>) {
    let (finished, _) = &shared.finished;
    spin_until("the reader thread to finish", || {
        *finished.lock().unwrap_or_else(PoisonError::into_inner)
    });
}

/// An end while a reopen's `start` waits: the start asks the reader's
/// question (is the camera still open?) at its next look, the closing
/// camera says no, and the start returns with no child, so the reader
/// thread finishes and the end is `Ended` within its bound (ADR-0032;
/// issue #1135). The poke is the fake's look. `Terminated` is the first
/// child's: the reopen's step b gave it up by terminating it before the
/// start.
fn an_end_during_a_reopens_start(haste: Haste, bound: Duration) {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    rig.backend.hold_starts();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    rig.backend.wait_starts(2);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(haste, start);
    rig.backend.poke_starts();
    spin_finished(&shared);
    let just_before = start + bound - Duration::from_nanos(1);
    assert_eq!(
        settled(&mut *ending, just_before),
        EndState::Ended(How::Terminated)
    );
    assert!(rig.capture.left_behind(start).is_none());
    assert_eq!(rig.backend.children().len(), 1);
    rig.backend.open_starts();
    rig.backend.join_children();
}

#[test]
fn an_end_during_a_reopen_leaves_no_child() {
    an_end_during_a_reopens_start(Haste::Ordinary, END_FINAL_BOUND);
}

#[test]
fn a_quit_during_a_reopens_start_is_ended_within_its_bound() {
    an_end_during_a_reopens_start(Haste::Leaving, LEAVING_FINAL_BOUND);
}

/// Polls past `NotEnded` until `Ended`.
fn settled_ended(ending: &mut dyn Ending, now: Instant) -> EndState {
    loop {
        match ending.state(now) {
            ended @ EndState::Ended(_) => return ended,
            _ => thread::yield_now(),
        }
    }
}

/// One case per place a reopen can be paused: waiting for the old child
/// (b), listing (d), starting (e, f), waiting for the new child (g). The
/// end comes there; nothing starts or opens after it, `closing` stays set
/// and the reader thread finishes.
#[test]
fn an_end_at_each_step_of_a_reopen_starts_nothing_after() {
    for step in ['b', 'd', 'f', 'g'] {
        let rig = Rig::new();
        match step {
            'b' => rig.backend.script([Script::Ignores]),
            'g' => rig.backend.script([Script::Opens, Script::NeverOpens]),
            _ => {}
        }
        let (camera, _receivers) = rig.open();
        let shared = Arc::clone(&camera.shared);
        match step {
            'd' => rig.listing.hold(),
            'f' => rig.backend.hold_starts(),
            _ => {}
        }
        rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
        match step {
            'b' => rig.backend.book().wait_count(&Call::Acted, 1),
            'd' => rig.listing.wait_entered(1),
            'f' => rig.backend.wait_starts(2),
            _ => rig.backend.child(1).system.wait_opens(1),
        }
        let starts = rig.backend.starts();
        let start = Instant::now();
        let mut ending = Box::new(camera).end(Haste::Ordinary, start);
        rig.listing.release();
        rig.backend.open_starts();
        for child in rig.backend.children() {
            child.release();
        }
        let late = start + END_ASK_BOUND;
        assert!(
            matches!(settled_ended(&mut *ending, late), EndState::Ended(_)),
            "step {step}"
        );
        assert_eq!(rig.backend.starts(), starts, "step {step}");
        let opened: u64 = rig
            .backend
            .children()
            .iter()
            .map(|c| c.system.opens())
            .sum();
        let expected = if step == 'g' { 2 } else { 1 };
        assert_eq!(opened, expected, "step {step}");
        if step == 'f' {
            // Nobody poked the held start, so it never asked: it went on
            // once opened and made its child, which the record's look at
            // `closing` ended (the path of step f, not the start's question).
            assert_eq!(rig.backend.children().len(), 2, "step {step}");
        }
        assert!(shared.lock().closing, "step {step}");
        wait_finished(&shared);
        rig.backend.join_children();
    }
}

/// A reopen that finishes after an end leaves `closing` set: watched at
/// every step until the reader thread has returned.
#[test]
fn closing_is_never_cleared() {
    let rig = Rig::new();
    rig.backend.script([Script::Opens, Script::NeverOpens]);
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    rig.backend.child(1).system.wait_opens(1);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    // The reopen sees the end inside its wait and returns.
    loop {
        assert!(shared.lock().closing, "closing was cleared");
        let (finished, _) = &shared.finished;
        if *finished.lock().unwrap_or_else(PoisonError::into_inner) {
            break;
        }
        thread::yield_now();
    }
    assert!(matches!(
        settled_ended(&mut *ending, start + END_ASK_BOUND),
        EndState::Ended(_)
    ));
    assert!(shared.lock().closing);
    rig.backend.join_children();
}

/// An end while a reopen waits for its new child's answer: the reader
/// thread gives the child up by terminating it, so the end says
/// `Terminated` without waiting for the ask bound. Just before that wait
/// (the child started, its `Open` not yet sent) the guard terminates it:
/// `Terminated` too; just after (the child opened) the end's ask is what
/// ends it: `ByItself` (the two tests below).
#[test]
fn an_end_during_a_reopens_wait_is_ended_by_terminating() {
    let rig = Rig::new();
    rig.backend.script([Script::Opens, Script::NeverOpens]);
    let (camera, _receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    // The reader thread inside its wait on the new child's wake (the
    // wait's deadline is set before the wait counts as entered).
    rig.backend.child(1).host.wait_waits(1);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

/// An end just before a reopen's wait: the new child is started and its
/// `Open` is being sent (the sends held) as the end comes; the second look
/// at `closing` lets its guard terminate it.
#[test]
fn an_end_just_before_a_reopens_wait_is_ended_by_terminating() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    rig.backend.hold_sends();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let child = rig.backend.child(1);
    child.to_child.wait_puts(1);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    child.to_child.release_puts();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

/// An end just after a reopen's child opened: the end's ask (its sender's
/// drop) ends the child, and nothing had to be terminated.
#[test]
fn an_end_just_after_a_reopens_child_opened_is_ended_by_itself() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Opened), 1);
    // The old child was terminated by the reopen, before the end: waited
    // out of the camera's state (the reader's next turn forgets it), so
    // that only the end's own doing is judged.
    while camera.shared.lock().watches.len() > 1 {
        thread::yield_now();
    }
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ended(&mut *ending, start), How::ByItself);
    assert_eq!(rig.backend.child(1).process.terminated(), 0);
    rig.backend.join_children();
}

/// An end whose ask (its sender's drop) has ended the child before the
/// reader thread is poked: the reader sees the channel's end while the
/// camera closes, which is the end that was asked, not a loss. The reader
/// is held at its first wait while the end's first half runs and the child
/// exits; it then wakes on the channel's end alone.
#[test]
fn an_end_whose_childs_exit_is_seen_before_the_poke_is_ended_by_itself() {
    let rig = Rig::new();
    let (entered, held) = std::sync::mpsc::channel();
    let (go, release) = std::sync::mpsc::channel::<()>();
    let mut once = true;
    rig.backend.on_next_wake_entry(Box::new(move || {
        if once && thread::current().name() == Some("garim-capture-ring") {
            once = false;
            let _ = entered.send(());
            let _ = release.recv();
        }
    }));
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    held.recv().unwrap();
    let book = rig.backend.book();
    let failed = book.counts_now().1;
    // The end's first half, without its poke: the child ends by itself.
    drop(shared.close());
    rig.backend.child(0).process.wait_code();
    go.send(()).unwrap();
    wait_finished(&shared);
    assert_eq!(book.counts_now().1, failed, "an error was published");
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(ended(&mut *ending, start), How::ByItself);
    assert_eq!(rig.backend.child(0).process.terminated(), 0);
    assert!(
        !book
            .calls()
            .iter()
            .any(|call| matches!(call, Call::Lost(_)))
    );
    rig.backend.join_children();
}

/// The reader thread held at its first read of the clock after `arm`:
/// `held` hears when it is there, and it goes on when `go` is sent (or
/// dropped).
struct HeldRead {
    armed: Arc<std::sync::atomic::AtomicBool>,
    held: std::sync::mpsc::Receiver<()>,
    go: std::sync::mpsc::Sender<()>,
}

impl HeldRead {
    fn on(rig: &Rig) -> HeldRead {
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (entered, held) = std::sync::mpsc::channel();
        let (go, release) = std::sync::mpsc::channel::<()>();
        let (release, armed_here) = (Mutex::new(release), Arc::clone(&armed));
        rig.clock.tick_on_read(Arc::new(move || {
            let on_the_reader = thread::current().name() == Some("garim-capture-ring");
            if on_the_reader && armed_here.swap(false, Ordering::SeqCst) {
                let _ = entered.send(());
                let _ = release
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .recv();
            }
        }));
        HeldRead { armed, held, go }
    }

    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn wait_held(&self) {
        spin_until("the reader held at its clock read", || {
            self.held.try_recv().is_ok()
        });
    }

    fn release(&self) {
        self.go.send(()).unwrap();
    }
}

/// Counts the reader thread's entries into the next child's waits.
fn reader_waits(rig: &Rig) -> Arc<AtomicU64> {
    let entered = Arc::new(AtomicU64::new(0));
    let counting = Arc::clone(&entered);
    rig.backend.on_next_wake_entry(Box::new(move || {
        if thread::current().name() == Some("garim-capture-ring") {
            counting.fetch_add(1, Ordering::SeqCst);
        }
    }));
    entered
}

/// Yields until `done`; a wait that outlasts a generous count of yields
/// fails the test with `what` instead of hanging it.
fn spin_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..50_000_000_u64 {
        if done() {
            return;
        }
        thread::yield_now();
    }
    panic!("waited too long for {what}");
}

fn until_at_least(count: &AtomicU64, n: u64) {
    spin_until("the reader's waits", || count.load(Ordering::SeqCst) >= n);
}

/// Writes child 0's `n`-th frame (the ones before it again, as a fresh
/// writer must) with the frame signal on each publication: the ring
/// signals only the first publication since the host last looked.
fn signal_frame(rig: &Rig, n: u64) {
    let child = rig.backend.child(0);
    let words = child.region.words();
    let mut writer = Writer::new(words, size(), start_value(words).unwrap()).unwrap();
    let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, rig.clock.now());
    let mut signal = child.notify.clone();
    for _ in 0..n {
        assert!(writer.publish(&frame, 1, || signal.frame()));
    }
}

/// Writes the `n`-th frame once the reader thread waits (its `n`-th
/// wait), the reader held at the clock read of its look at the ring.
fn hold_the_reader_before_a_hand_over(rig: &Rig, held: &HeldRead, waits: &AtomicU64, n: u64) {
    until_at_least(waits, n);
    held.arm();
    signal_frame(rig, n);
    held.wait_held();
}

/// Waits until the publisher has handed over `count` frames.
fn until_published(rig: &Rig, count: u64) {
    let book = rig.backend.book();
    spin_until("the publisher's hand-overs", || {
        book.counts_now().0 >= count
    });
}

/// What a receiver is told now; a frame there fails the test.
fn told_now(receivers: &mut [FrameReceiver]) -> CaptureErrorKind {
    kind(receivers[0].next_frame(Duration::ZERO).unwrap_err())
}

/// A frame the reader hands over after `end` returned (it was inside its
/// look at the ring as the end came) is never handed out: the end closed
/// the receivers' mailboxes itself. The reader's turns run on a thread of
/// the test's, which keeps the reader (and its publisher, whose drop would
/// close the mailboxes too) until the test has looked.
#[test]
fn no_frame_is_handed_out_after_end_returned() {
    let rig = Rig::new();
    let waits = reader_waits(&rig);
    let held = HeldRead::on(&rig);
    let (camera, mut reader, mut receivers) = rig
        .capture
        .open_unstarted(&FakeSystem::device(), request(WhenGone::NotFound))
        .unwrap();
    let book = rig.backend.book();
    let turns = thread::Builder::new()
        .name(String::from("garim-capture-ring"))
        .spawn(move || {
            for _ in 0..100_000 {
                if book.counts_now().0 != 0 {
                    return reader;
                }
                reader.turn();
            }
            panic!("waited too long for the reader's first hand-over");
        })
        .unwrap();
    hold_the_reader_before_a_hand_over(&rig, &held, &waits, 1);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    held.release();
    let reader = turns.join().unwrap();
    assert_eq!(told_now(&mut receivers), CaptureErrorKind::Other);
    drop(reader);
    finish_ending(&rig, &mut *ending, start);
}

/// A frame waiting in a mailbox as the camera is dropped (the reader held
/// inside its turn) is not handed out after the drop, nor the frame the
/// reader hands over late.
#[test]
fn a_dropped_cameras_receivers_get_no_frame_after_the_drop() {
    let rig = Rig::new();
    let waits = reader_waits(&rig);
    let held = HeldRead::on(&rig);
    let (camera, mut receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    until_at_least(&waits, 1);
    signal_frame(&rig, 1);
    until_published(&rig, 1);
    hold_the_reader_before_a_hand_over(&rig, &held, &waits, 2);
    drop(camera);
    assert_eq!(told_now(&mut receivers), CaptureErrorKind::Other);
    held.release();
    until_published(&rig, 2);
    assert_eq!(told_now(&mut receivers), CaptureErrorKind::Other);
    wait_finished(&shared);
    rig.backend.join_children();
}

/// A frame that waits in a mailbox as the end comes is not handed out
/// after the end returned, while the reader is still inside its turn and
/// after its late hand-over.
#[test]
fn a_frame_waiting_at_the_end_is_not_handed_out() {
    let rig = Rig::new();
    let waits = reader_waits(&rig);
    let held = HeldRead::on(&rig);
    let (camera, mut receivers) = rig.open();
    until_at_least(&waits, 1);
    signal_frame(&rig, 1);
    until_published(&rig, 1);
    hold_the_reader_before_a_hand_over(&rig, &held, &waits, 2);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    assert_eq!(told_now(&mut receivers), CaptureErrorKind::Other);
    held.release();
    until_published(&rig, 2);
    assert_eq!(told_now(&mut receivers), CaptureErrorKind::Other);
    finish_ending(&rig, &mut *ending, start);
}

/// A receiver blocked in a long wait as the end comes is woken by the end
/// itself with `capture(Other)`, not left to its timeout nor to the
/// reader's later drop of its publisher. The tests here
/// cannot see the mailbox's waiter count, so the receiver's thread signals
/// just before its call and the test yields a while after; the join is
/// bounded, so a missing wake fails the test instead of hanging it.
#[test]
fn a_receiver_blocked_at_the_end_returns_other_at_once() {
    let rig = Rig::new();
    // The reader is held at its first wait until the join, so its
    // publisher, whose drop would wake the receiver too, outlives it.
    let (entered, held) = std::sync::mpsc::channel();
    let (go, release) = std::sync::mpsc::channel::<()>();
    let mut once = true;
    rig.backend.on_next_wake_entry(Box::new(move || {
        if once && thread::current().name() == Some("garim-capture-ring") {
            once = false;
            let _ = entered.send(());
            let _ = release.recv();
        }
    }));
    let (camera, mut receivers) = rig.open();
    spin_until("the reader held at its first wait", || {
        held.try_recv().is_ok()
    });
    let mut receiver = receivers.remove(0);
    let (calling, called) = std::sync::mpsc::channel();
    let waiter = thread::spawn(move || {
        let _ = calling.send(());
        receiver
            .next_frame(Duration::from_secs(86_400))
            .map(|_| ())
            .map_err(kind)
    });
    spin_until("the receiver's call", || called.try_recv().is_ok());
    for _ in 0..100_000 {
        thread::yield_now();
    }
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    spin_until("the receiver's wake", || waiter.is_finished());
    assert_eq!(waiter.join().unwrap(), Err(CaptureErrorKind::Other));
    go.send(()).unwrap();
    finish_ending(&rig, &mut *ending, start);
}

/// The places of a reopen the fakes can hold that `an_end_at_each_step…`
/// does not: before step a (the turn's listing check holds it), at step c
/// (the old child outlives its bound as the end comes), and between asking
/// the new child to open and the second look at `closing` (the host's
/// sends are held). Nothing starts after the end, and it ends.
#[test]
fn an_end_at_steps_a_and_c_and_inside_the_ask_starts_nothing_after() {
    for step in ['a', 'c', 'w'] {
        let rig = Rig::new();
        match step {
            'c' => rig.backend.script([Script::Ignores]),
            'w' => rig.backend.script([Script::Opens, Script::NeverOpens]),
            _ => {}
        }
        let (camera, mut receivers) = rig.open();
        let shared = Arc::clone(&camera.shared);
        let book = rig.backend.book();
        match step {
            'a' => {
                rig.listing.hold();
                assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
            }
            'w' => rig.backend.hold_sends(),
            _ => {}
        }
        rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
        match step {
            'a' => rig.listing.wait_entered(1),
            'c' => {
                book.wait_count(&Call::Acted, 1);
                let child = rig.backend.child(0);
                while !child.process.is_waited() {
                    thread::yield_now();
                }
            }
            _ => rig.backend.child(1).to_child.wait_puts(1),
        }
        let starts = rig.backend.starts();
        let start = Instant::now();
        let mut ending = Box::new(camera).end(Haste::Ordinary, start);
        if step == 'c' {
            rig.clock.advance(END_FINAL_BOUND);
        }
        rig.listing.release();
        for child in rig.backend.children() {
            child.to_child.release_puts();
        }
        let late = start + END_ASK_BOUND;
        for child in rig.backend.children() {
            child.release();
        }
        assert!(
            matches!(settled_ended(&mut *ending, late), EndState::Ended(_)),
            "step {step}"
        );
        assert_eq!(rig.backend.starts(), starts, "step {step}");
        if step == 'a' {
            assert!(!book.calls().contains(&Call::Acted), "step {step}");
        }
        if step == 'w' {
            assert!(rig.backend.child(1).process.terminated() >= 1);
        }
        assert!(shared.lock().closing, "step {step}");
        wait_finished(&shared);
        rig.backend.join_children();
    }
}

/// A child that rewrites a slot's length under a frame: the stream fails
/// at once (no wait for the receivers' timeout) and the child is ended.
#[test]
fn a_child_that_corrupts_a_slot_header_mid_stream_fails_the_stream_at_once() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    let child = rig.backend.child(0);
    rig.deliver(0);
    assert!(next(&mut receivers).is_ok());
    // The next publication's slot, its length word, written as no child
    // writes it, then published with its signal.
    let words = child.region.words();
    let mut writer = Writer::new(words, size(), start_value(words).unwrap()).unwrap();
    let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, rig.clock.now());
    let mut signal = child.notify.clone();
    let slot_length = crate::process::ring::slot_length_word(size(), 2).unwrap();
    assert!(writer.publish_with(
        &frame,
        1,
        || signal.frame(),
        || words[slot_length].store(1, std::sync::atomic::Ordering::Relaxed)
    ));
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Other
    );
    assert_eq!(child.process.wait_code(), FAKE_TERMINATED);
    rig.finish(camera);
}

/// macOS' look-up: the device gone, the system's default (not the first
/// listed) opens.
#[test]
fn the_device_gone_opens_the_systems_default_not_the_first_listed() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open_with(WhenGone::OpenDefault).unwrap();
    let book = rig.backend.book();
    book.use_the_default();
    let (first, default) = (
        DeviceId(String::from("first")),
        DeviceId(String::from("default")),
    );
    rig.listing.set(Ok([&first, &default]
        .map(|id| crate::capture::Device {
            id: id.clone(),
            name: id.0.clone(),
        })
        .to_vec()));
    rig.listing.set_default(Ok(Some(default.clone())));
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert!(
        book.calls()
            .contains(&Call::DeviceRule(LookUp::TheDeviceOrDefault))
    );
    assert!(book.calls().contains(&Call::Reopened(default.clone())));
    assert_eq!(rig.backend.child(1).system.opened_device(), Some(default));
    rig.finish(camera);
}

/// A default the listing just read does not hold, or none, is no device;
/// a default that cannot be read is a failed listing.
#[test]
fn a_default_not_listed_is_no_device_and_a_failed_one_is_a_failed_listing() {
    let failed = StageError::capture(CaptureErrorKind::Busy);
    for (default, answer) in [
        (
            Ok(Some(DeviceId(String::from("elsewhere")))),
            Answer::NoDevice,
        ),
        (Ok(None), Answer::NoDevice),
        (Err(failed), Answer::ListingFailed),
    ] {
        let rig = Rig::new();
        let (camera, mut receivers) = rig.open_with(WhenGone::OpenDefault).unwrap();
        let book = rig.backend.book();
        book.use_the_default();
        rig.listing.set(Ok(vec![crate::capture::Device {
            id: DeviceId(String::from("another")),
            name: String::from("another"),
        }]));
        rig.listing.set_default(default);
        rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
        book.wait_count(&Call::Answered(answer), 1);
        assert_eq!(rig.backend.starts(), 1, "{answer:?}");
        // The look-up's error replaced the act's `Timeout` in the mailbox.
        let expected = match answer {
            Answer::ListingFailed => CaptureErrorKind::Busy,
            _ => CaptureErrorKind::NotFound,
        };
        assert_eq!(
            kind(next(&mut receivers).unwrap_err()),
            expected,
            "{answer:?}"
        );
        rig.finish(camera);
    }
}

/// The limiter's choice: a code no one knows is logged as the code alone,
/// without the child's three numbers; a known code with them.
#[test]
fn an_unknown_log_code_is_logged_without_its_numbers() {
    let rig = Rig::new();
    let numbers = [7, 8, 9];
    let unknown = super::super::reader::logged(&rig.backend, 0x0200, numbers);
    assert_eq!(unknown.numbers, None);
    let known = super::super::reader::logged(&rig.backend, FAKE_LOG_CODE, numbers);
    assert_eq!(known.numbers, Some(numbers));
    assert_eq!(known.words, "the fake backend's line");
}

// ---- Reopen ---------------------------------------------------------------

#[test]
fn an_ask_acts_without_waiting_for_a_frame() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(rig.backend.starts(), 2);
    assert!(rig.backend.child(0).process.has_exited());
    rig.finish(camera);
}

#[test]
fn an_ask_after_a_reopen_reaches_the_new_child() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let reopener = rig.reopener(&camera);
    let book = rig.backend.book();
    for count in 1..=2 {
        reopener.ask.as_ref()(ReopenCause::User);
        book.wait_count(&Call::Answered(Answer::Opened), count);
    }
    assert_eq!(rig.backend.starts(), 3);
    rig.finish(camera);
}

#[test]
fn an_ask_while_no_child_is_alive_starts_one() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert!(next(&mut receivers).is_err());
    let book = rig.backend.book();
    book.wait_count(&Call::Lost(CaptureErrorKind::Other), 1);
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(
        next(&mut receivers),
        Err(StageError::capture(CaptureErrorKind::Timeout))
    );
    rig.deliver(1);
    assert!(next(&mut receivers).is_ok());
    rig.finish(camera);
}

/// The ask half of a [`Reopener`].
type Ask = Box<dyn Fn(ReopenCause) + Send>;

/// Where the test leaves an ask for the reader thread's wait entry: the
/// entry blocks in `take` until the slot is filled or given up.
#[derive(Default)]
struct AskSlot {
    held: Mutex<(Option<Ask>, bool)>,
    filled: std::sync::Condvar,
}

impl AskSlot {
    fn take(&self) -> Option<Ask> {
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        self.filled
            .wait_while(held, |(_, done)| !*done)
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .take()
    }

    fn fill(&self, ask: Option<Ask>) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if ask.is_some() {
            held.0 = ask;
        }
        held.1 = true;
        drop(held);
        self.filled.notify_all();
    }
}

/// Gives the slot up when dropped: a test that panics before filling it
/// does not leave the reader thread blocked in its wait's entry.
struct GiveUp(Arc<AskSlot>);

impl Drop for GiveUp {
    fn drop(&mut self) {
        self.0.fill(None);
    }
}

/// The ask is made at the entry of the reader thread's first wait, after
/// its turn has cleared `asked` and before the wait blocks: a lost ask
/// hangs here (nobody moves the clock). The hook acts only on the reader
/// thread (the open's own waits are on the test's thread) and holds that
/// entry until the test has filled the slot, so the ask lands in that
/// window however the threads are scheduled; the reader's first turn only
/// drains, so the child is still alive when the slot is filled.
#[test]
fn a_poke_between_the_check_and_the_wait_is_not_lost() {
    let rig = Rig::new();
    let slot = Arc::new(AskSlot::default());
    let _give_up = GiveUp(Arc::clone(&slot));
    let waiting = Arc::clone(&slot);
    rig.backend.on_next_wake_entry(Box::new(move || {
        if thread::current().name() == Some("garim-capture-ring")
            && let Some(ask) = waiting.take()
        {
            ask(ReopenCause::User);
        }
    }));
    let (camera, _receivers) = rig.open();
    slot.fill(Some(rig.reopener(&camera).ask));
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Opened), 1);
    rig.finish(camera);
}

#[test]
fn an_ask_right_after_a_failed_child_waits_for_its_exit() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, mut receivers) = rig.open();
    let child = rig.backend.child(0);
    child
        .system
        .fail(StageError::capture(CaptureErrorKind::NotFound));
    assert!(next(&mut receivers).is_err());
    let book = rig.backend.book();
    book.wait_count(&Call::Lost(CaptureErrorKind::NotFound), 1);
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    book.wait_count(&Call::Acted, 1);
    // Step b waits on the old child; nobody moves the clock.
    while !child.process.is_waited() {
        thread::yield_now();
    }
    assert_eq!(rig.backend.starts(), 1);
    child.release();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(rig.backend.starts(), 2);
    rig.finish(camera);
}

#[test]
fn a_reopen_sends_the_error_then_a_new_generation() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.deliver(0);
    let first = next(&mut receivers).unwrap();
    rig.backend.hold_starts();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    assert_eq!(
        next(&mut receivers),
        Err(StageError::capture(CaptureErrorKind::Timeout))
    );
    rig.backend.open_starts();
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Opened), 1);
    rig.deliver(1);
    let second = next(&mut receivers).unwrap();
    assert_ne!(first, second);
    rig.finish(camera);
}

#[test]
fn two_children_never_share_a_generation() {
    // The same epoch from two children: the key is (child, epoch).
    let words: Vec<_> = (0..crate::process::ring::words_for(size()).unwrap())
        .map(|_| std::sync::atomic::AtomicU64::new(0))
        .collect();
    crate::process::ring::init(&words, size(), 9);
    let mut writer = Writer::new(&words, size(), 9).unwrap();
    let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let at = CaptureTime::from_duration(Duration::from_millis(1));
    let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, at);
    let (mut publisher, mut receivers) =
        crate::handoff::hand_off(size(), NonZeroU8::MIN, None).unwrap();
    let reader = Reader::new(&words, size()).unwrap();
    let mut key = None;
    let mut generations = Vec::new();
    for child in [1, 2] {
        let mut cursor = super::super::reader::Cursor {
            n: 0,
            time: CaptureTime::from_duration(Duration::ZERO),
        };
        assert!(writer.publish(&frame, 1, || {}));
        cursor.n = writer_published(&words) - 1;
        let taken = super::super::reader::take_frame(
            &reader,
            &mut publisher,
            &mut cursor,
            &mut key,
            child,
            &|| at,
        );
        assert_eq!(taken, super::super::reader::Taken::Handed);
        generations.push(
            receivers[0]
                .next_frame(Duration::ZERO)
                .unwrap()
                .frame()
                .generation(),
        );
    }
    assert_ne!(generations[0], generations[1]);
}

/// The host's take reads its clock, then the child stamps a frame (later
/// by the clock) and publishes it, then the take looks at the ring: a
/// correct frame, not one "from the future".
#[test]
fn a_frame_stamped_after_the_hosts_clock_read_but_published_before_the_peek_is_ready() {
    let clock = FakeClock::new(Duration::from_secs(100));
    let words: Vec<_> = (0..crate::process::ring::words_for(size()).unwrap())
        .map(|_| std::sync::atomic::AtomicU64::new(0))
        .collect();
    crate::process::ring::init(&words, size(), 9);
    let mut writer = Writer::new(&words, size(), 9).unwrap();
    let (mut publisher, mut receivers) =
        crate::handoff::hand_off(size(), NonZeroU8::MIN, None).unwrap();
    let reader = Reader::new(&words, size()).unwrap();
    let mut cursor = super::super::reader::Cursor {
        n: 0,
        time: CaptureTime::from_duration(Duration::ZERO),
    };
    let mut key = None;
    // A take that began here and read its clock now would judge the
    // frame below from the future; the look reads it after the publish.
    clock.advance(Duration::from_millis(1));
    let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, clock.now());
    assert!(writer.publish(&frame, 1, || {}));
    let taken = super::super::reader::take_frame(
        &reader,
        &mut publisher,
        &mut cursor,
        &mut key,
        1,
        &|| clock.now(),
    );
    assert_eq!(taken, super::super::reader::Taken::Handed);
    assert!(receivers[0].next_frame(Duration::ZERO).is_ok());
}

/// The publications the writer has made so far (`published / 2`).
fn writer_published(words: &[std::sync::atomic::AtomicU64]) -> u64 {
    words[5].load(Ordering::SeqCst) / 2
}

#[test]
fn the_next_child_starts_only_after_the_old_ones_exit() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Acted, 1);
    let child = rig.backend.child(0);
    while child.process.terminated() == 0 {
        thread::yield_now();
    }
    assert_eq!(rig.backend.starts(), 1);
    child.release();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(rig.backend.starts(), 2);
    rig.finish(camera);
}

#[test]
fn the_device_is_chosen_at_the_next_start_from_the_merged_causes() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open_with(WhenGone::OpenDefault).unwrap();
    let other = DeviceId(String::from("another camera"));
    rig.listing.set(Ok(vec![crate::capture::Device {
        id: other.clone(),
        name: String::from("another"),
    }]));
    let reopener = rig.reopener(&camera);
    let book = rig.backend.book();
    reopener.ask.as_ref()(ReopenCause::Device);
    book.wait_count(&Call::Acted, 1);
    // Joined while the old child is awaited: merged before the look-up.
    reopener.ask.as_ref()(ReopenCause::User);
    rig.backend.child(0).release();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    let calls = book.calls();
    assert!(calls.contains(&Call::DeviceRule(LookUp::TheDeviceOrFirstListed)));
    assert!(calls.contains(&Call::Reopened(other.clone())));
    assert_eq!(rig.backend.child(1).system.opened_device(), Some(other));
    rig.finish(camera);
}

#[test]
fn a_joined_request_starts_no_second_reopen() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let reopener = rig.reopener(&camera);
    let book = rig.backend.book();
    reopener.ask.as_ref()(ReopenCause::User);
    book.wait_count(&Call::Acted, 1);
    reopener.ask.as_ref()(ReopenCause::User);
    reopener.ask.as_ref()(ReopenCause::Device);
    rig.backend.child(0).release();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    // One more turn of the loop has nothing to do.
    reopener.ask.as_ref()(ReopenCause::Permission);
    book.wait_count(&Call::Answered(Answer::Opened), 2);
    assert_eq!(rig.backend.starts(), 3);
    let acted = book.calls().iter().filter(|c| **c == Call::Acted).count();
    assert_eq!(acted, 2);
    rig.finish(camera);
}

#[test]
fn each_of_the_seven_answers_reaches_the_policy() {
    let busy = StageError::capture(CaptureErrorKind::Busy);
    let cases: [(Answer, Vec<Script>); 7] = [
        (Answer::Opened, vec![]),
        (Answer::Failed, vec![Script::Opens, Script::FailsOpen(busy)]),
        (Answer::ChildEnded, vec![Script::Opens, Script::DiesAtOnce]),
        (Answer::ListingFailed, vec![]),
        (Answer::NoDevice, vec![]),
        (Answer::StartFailed, vec![Script::Opens, Script::FailsStart]),
        (Answer::OldChildNotEnded, vec![Script::Ignores]),
    ];
    for (answer, scripts) in cases {
        let rig = Rig::new();
        rig.backend.script(scripts);
        let (camera, _receivers) = rig.open();
        match answer {
            Answer::ListingFailed => rig
                .listing
                .set(Err(StageError::capture(CaptureErrorKind::Other))),
            Answer::NoDevice => rig.listing.set(Ok(Vec::new())),
            _ => {}
        }
        rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
        let book = rig.backend.book();
        if answer == Answer::OldChildNotEnded {
            book.wait_count(&Call::Acted, 1);
            let child = rig.backend.child(0);
            while child.process.waiters() == 0 {
                thread::yield_now();
            }
            rig.clock.advance(END_FINAL_BOUND);
        }
        book.wait_count(&Call::Answered(answer), 1);
        // Counted once the reader thread has returned: no late second one.
        rig.finish(camera);
        let answers = book
            .calls()
            .into_iter()
            .filter(|c| matches!(c, Call::Answered(_)))
            .count();
        assert_eq!(answers, 1, "{answer:?}");
    }
}

/// `ProcessNotStarted` is the answer of `open` alone (ADR-0032): a reopen
/// whose child cannot be started tells the receiver nothing of that kind.
#[test]
fn a_reopen_that_cannot_start_its_child_publishes_no_process_not_started() {
    let rig = Rig::new();
    rig.backend.script([Script::Opens, Script::FailsStart]);
    let (camera, mut receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Answered(Answer::StartFailed), 1);
    // The first look takes the act's published `Timeout`; the second asks
    // the hook, which has no stored kind (the act cleared it, and a failed
    // start stores none) and so answers a plain `Timeout`.
    for look in 0..2 {
        let Err(error) = receivers[0].next_frame(Duration::ZERO) else {
            panic!("look {look} gave a frame");
        };
        assert_eq!(kind(error), CaptureErrorKind::Timeout, "look {look}");
    }
    rig.finish(camera);
}

#[test]
fn a_state_record_can_act() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let book = rig.backend.book();
    book.act_on_states();
    rig.backend
        .child(0)
        .states()
        .unwrap()
        .report(ChildState::Disconnected);
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(rig.backend.starts(), 2);
    rig.finish(camera);
}

#[test]
fn withdrawn_after_the_old_child_ends() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Acted, 1);
    let child = rig.backend.child(0);
    while child.process.waiters() == 0 {
        thread::yield_now();
    }
    rig.clock.advance(END_FINAL_BOUND);
    book.wait_count(&Call::Answered(Answer::OldChildNotEnded), 1);
    assert!(!book.calls().contains(&Call::Withdrawn));
    child.release();
    book.wait_count(&Call::Withdrawn, 1);
    assert_eq!(rig.backend.starts(), 1);
    rig.finish(camera);
}

#[test]
fn reopening_never_waits_on_a_running_reopen() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let reopener = rig.reopener(&camera);
    rig.listing.hold();
    reopener.ask.as_ref()(ReopenCause::User);
    rig.listing.wait_entered(1);
    // Hangs if `reopening` took a lock the reopen holds across its listing.
    assert!(reopener.reopening.as_ref()());
    rig.listing.release();
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Opened), 1);
    assert!(!reopener.reopening.as_ref()());
    rig.finish(camera);
}

/// After a reopen whose new child ended before it answered, the host
/// publishes nothing beyond the act's `Timeout`: what a silent receiver is
/// told is the policy's hook's (here a kind the fake policy is set to).
#[test]
fn after_a_child_that_ended_before_answering_the_receivers_hear_the_policys_hook() {
    let rig = Rig::new();
    rig.backend.script([Script::Opens, Script::DiesAtOnce]);
    let (camera, mut receivers) = rig.open();
    let book = rig.backend.book();
    book.answer_silences_with(CaptureErrorKind::Permission);
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    book.wait_count(&Call::Answered(Answer::ChildEnded), 1);
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Timeout
    );
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Permission);
    rig.finish(camera);
}

/// The order of a turn's look at the ring: the host's clock is read only
/// once the frame is seen. The clock moves 1 ms on every read, and each
/// read on the reader thread makes the child stamp a frame "now" and
/// publish it: a take that read the clock before its look would find the
/// newest frame later than its reading, fail the stream and lose the
/// child.
#[test]
fn a_frame_stamped_after_the_turns_clock_read_is_taken_not_judged_from_the_future() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    let child = rig.backend.child(0);
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let stamping = Arc::clone(&child);
    let (clock, armed_here) = (rig.clock.clone(), Arc::clone(&armed));
    rig.clock.tick_on_read(Arc::new(move || {
        let on_the_reader = thread::current().name() == Some("garim-capture-ring");
        if !on_the_reader || !armed_here.load(Ordering::SeqCst) {
            return;
        }
        let words = stamping.region.words();
        let Some(mut writer) = start_value(words).and_then(|v| Writer::new(words, size(), v))
        else {
            return;
        };
        let picture = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
        let frame = picture.frame(garim_core::CaptureGeneration::next(), 0, clock.now());
        let mut signal = stamping.notify.clone();
        assert!(writer.publish(&frame, 1, || signal.frame()));
    }));
    // A record wakes the thread; its turn reads the clock.
    child.logger().unwrap().log(FAKE_LOG_CODE, [0; 3]);
    assert!(next(&mut receivers).is_ok());
    armed.store(false, Ordering::SeqCst);
    assert_eq!(child.process.terminated(), 0);
    rig.finish(camera);
}

// ---- The receivers' silence (5.7) ------------------------------------------

#[test]
fn a_silent_receiver_moves_the_mark_through_the_policys_hook() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.deliver(0);
    assert!(next(&mut receivers).is_ok());
    let book = rig.backend.book();
    // The publisher counts a frame just after it hands it on.
    while !book.delivering() {
        thread::yield_now();
    }
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    assert!(!book.delivering());
    rig.finish(camera);
}

/// The policy hears of a loss before the receivers do, so a receiver that
/// takes the error and then waits hears the stored kind from the hook, not
/// a plain timeout. A frame first: an error marks the stream not
/// delivering, so the policy's book sees whether the error was already out
/// when `lost` was called.
#[test]
fn the_policy_is_told_of_a_loss_before_the_receivers() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.deliver(0);
    assert!(next(&mut receivers).is_ok());
    let book = rig.backend.book();
    // The publisher counts a frame just after it hands it on; with no
    // counts attached it never shows.
    assert!(book.calls().contains(&Call::Attach), "no counts attached");
    let mut looks = 0_u32;
    while !book.delivering() {
        looks += 1;
        assert!(looks < 10_000_000, "the handed frame was never counted");
        thread::yield_now();
    }
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Busy));
    book.wait_count(&Call::Lost(CaptureErrorKind::Busy), 1);
    assert_eq!(book.delivering_at_losses(), [true]);
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Busy
    );
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Busy);
    rig.finish(camera);
}

/// The look-up's `NotFound` reaches the policy before the receivers: when
/// `lost` is called the publisher has put out the act's `Timeout` and not
/// yet the `NotFound` (the act's own error is out before `acted`).
#[test]
fn the_look_ups_not_found_reaches_the_policy_before_the_receivers() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.listing.set(Ok(Vec::new()));
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Answered(Answer::NoDevice), 1);
    let acted = book.failed_at(&Call::Acted).unwrap();
    assert_eq!(
        book.failed_at(&Call::Lost(CaptureErrorKind::NotFound)),
        Some(acted)
    );
    let mut heard = kind(next(&mut receivers).unwrap_err());
    if heard == CaptureErrorKind::Timeout {
        heard = kind(next(&mut receivers).unwrap_err());
    }
    assert_eq!(heard, CaptureErrorKind::NotFound);
    rig.finish(camera);
}

#[test]
fn the_lost_kind_stands_through_the_silence_until_a_reopen_acts() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Busy));
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Busy
    );
    for _ in 0..3 {
        assert_eq!(silence(&mut receivers), CaptureErrorKind::Busy);
    }
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Timeout
    );
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    rig.finish(camera);
}

#[test]
fn not_found_once_the_hosts_listing_misses_the_device() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Other
    );
    rig.listing.set(Ok(Vec::new()));
    // The hook asks for a check and answers the stored kind meanwhile.
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Other);
    let book = rig.backend.book();
    book.wait_count(&Call::ListingChecked, 1);
    assert_eq!(silence(&mut receivers), CaptureErrorKind::NotFound);
    rig.finish(camera);
}

/// A listing blocked on a gate: `reopening` and `end` return meanwhile
/// (they hang if the check held the camera's lock), and within a second
/// the hook asks for no second check.
#[test]
fn the_listing_check_runs_outside_the_lock_and_at_most_once_a_second() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    let reopener = rig.reopener(&camera);
    let book = rig.backend.book();
    rig.listing.hold();
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    assert!(book.check_wanted());
    // A frame wakes the thread if it is waiting; the check runs at its
    // next turn, and the frame is taken around it.
    rig.deliver(0);
    rig.listing.wait_entered(1);
    assert!(!reopener.reopening.as_ref()());
    rig.listing.release();
    book.wait_count(&Call::ListingChecked, 1);
    assert!(receivers[0].next_frame(LONG).is_ok());
    // Within the second: no second check is asked for.
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    assert!(!book.check_wanted());
    // A second later one is, and `end` returns while it is blocked.
    rig.listing.hold();
    rig.clock.advance(Duration::from_secs(1));
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    assert!(book.check_wanted());
    rig.deliver(0);
    rig.listing.wait_entered(2);
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    rig.listing.release();
    assert!(matches!(settled(&mut *ending, start), EndState::Ended(_)));
    assert_eq!(rig.listing.entered(), 2);
    rig.backend.join_children();
}

#[test]
fn a_look_up_that_finds_no_device_fails_with_not_found() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.listing.set(Ok(Vec::new()));
    rig.listing.hold();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    rig.listing.wait_entered(1);
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Timeout
    );
    rig.listing.release();
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::NotFound
    );
    let book = rig.backend.book();
    book.wait_count(&Call::Answered(Answer::NoDevice), 1);
    assert!(
        book.calls()
            .contains(&Call::Lost(CaptureErrorKind::NotFound))
    );
    assert_eq!(rig.backend.starts(), 1);
    rig.finish(camera);
}

#[test]
fn an_old_loss_does_not_hide_a_reopens_error() {
    let rig = Rig::new();
    let busy = StageError::capture(CaptureErrorKind::Busy);
    rig.backend.script([Script::Opens, Script::FailsOpen(busy)]);
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Other
    );
    rig.backend.hold_starts();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Timeout
    );
    rig.backend.open_starts();
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Busy
    );
    rig.backend
        .book()
        .wait_count(&Call::Answered(Answer::Failed), 1);
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Busy);
    rig.finish(camera);
}

#[test]
fn the_hook_answers_a_plain_timeout_between_the_act_and_the_outcome() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Other
    );
    rig.backend.hold_starts();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Acted, 1);
    assert_eq!(
        kind(next(&mut receivers).unwrap_err()),
        CaptureErrorKind::Timeout
    );
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    book.set_gone(true);
    assert_eq!(silence(&mut receivers), CaptureErrorKind::NotFound);
    book.set_gone(false);
    rig.backend.open_starts();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    rig.finish(camera);
}

#[test]
fn opened_names_the_device_that_was_chosen() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    rig.reopener(&camera).ask.as_ref()(ReopenCause::User);
    let book = rig.backend.book();
    book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert!(book.calls().contains(&Call::Reopened(FakeSystem::device())));
    rig.finish(camera);
}

#[test]
fn the_listing_check_goes_on_while_no_child_lives() {
    let rig = Rig::new();
    let (camera, mut receivers) = rig.open();
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert!(next(&mut receivers).is_err());
    let book = rig.backend.book();
    book.wait_count(&Call::Lost(CaptureErrorKind::Other), 1);
    while !rig.backend.child(0).process.has_exited() {
        thread::yield_now();
    }
    rig.listing.set(Ok(Vec::new()));
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Other);
    // No child, no wake: the bounded idle wait runs the check.
    book.wait_count(&Call::ListingChecked, 1);
    assert!(book.gone());
    rig.finish(camera);
}

#[test]
fn counters_read_the_current_childs_ring() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let counters = camera.counters();
    assert_eq!(counters.ring, [0; 4]);
    assert_eq!(counters.pool_drops, 0);
    rig.finish(camera);
}

// ---- An open given up, and what is left behind (ADR-0032) ----------------

/// A question that says yes to its first `yes` asks and no to every later
/// one, and counts its asks.
struct Question {
    asks: AtomicU64,
    yes: AtomicU64,
}

impl Question {
    fn yes_for(yes: u64) -> Question {
        Question {
            asks: AtomicU64::new(0),
            yes: AtomicU64::new(yes),
        }
    }

    fn ask(&self) -> bool {
        self.asks.fetch_add(1, Ordering::SeqCst) < self.yes.load(Ordering::SeqCst)
    }

    fn asks(&self) -> u64 {
        self.asks.load(Ordering::SeqCst)
    }

    /// Every ask from now on says no.
    fn say_no(&self) {
        self.yes.store(0, Ordering::SeqCst);
    }
}

impl Rig {
    fn open_while(&self, question: &Question) -> Result<(Camera, Vec<FrameReceiver>), StageError> {
        let wanted = || question.ask();
        self.capture
            .open_while(&FakeSystem::device(), request(WhenGone::NotFound), &wanted)
    }
}

/// An open whose child never says `Opened` and ignores its terminate,
/// given up while it waits: returns what the open returned, with the
/// child still alive.
///
/// The return is awaited by the counted spin, not by `join` alone: a host
/// that did not ask while it waits would otherwise hang the test until the
/// runner's timeout. On a spin that runs out the clock is moved past the
/// ready bound first, so the open times out and the scope can join it.
fn given_up_while_awaiting(rig: &Rig, question: &Question) -> Result<(), StageError> {
    rig.backend.script([Script::NeverOpens]);
    thread::scope(|scope| {
        let (sent, returned) = std::sync::mpsc::channel();
        let opening = scope.spawn(move || {
            let _ = sent.send(rig.open_while(question).map(|_| ()));
        });
        let child = rig.backend.child(0);
        child.process.ignore();
        child.system.wait_opens(1);
        child.host.wait_waits(1);
        question.say_no();
        // The wait's slice: the next look.
        rig.clock.advance(TURN);
        let mut result = None;
        let spun = catch_unwind(AssertUnwindSafe(|| {
            spin_until("the open to return at the next look", || {
                result = returned.try_recv().ok();
                result.is_some()
            });
        }));
        if spun.is_err() {
            rig.clock.advance(READY);
            let _ = opening.join();
            panic!("the open did not return at the next look");
        }
        opening.join().unwrap();
        result.unwrap()
    })
}

/// The no is said first: it wakes nothing, so the failure's put is what
/// wakes the host, and its next look finds both. The answer is read before
/// the question is asked, so the child's own kind is what the open returns.
#[test]
fn a_childs_failure_and_a_no_in_the_same_look_is_the_childs_kind() {
    let rig = Rig::new();
    rig.backend.script([Script::NeverOpens]);
    let question = Question::yes_for(u64::MAX);
    let error = thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_while(&question).map(|_| ()));
        let child = rig.backend.child(0);
        child.system.wait_opens(1);
        child.host.wait_waits(1);
        question.say_no();
        let failed = Record::Failed {
            kind: CaptureErrorKind::NotFound,
        };
        assert_eq!(child.send(&failed), crate::process::seams::Put::Done);
        rig.clock.advance(TURN);
        opening.join().unwrap().unwrap_err()
    });
    assert_eq!(kind(error), CaptureErrorKind::NotFound);
    rig.backend.child(0).release();
    rig.backend.join_children();
}

#[test]
fn an_open_given_up_while_it_waits_for_opened_returns_at_the_next_look_and_terminates_its_child_once()
 {
    let rig = Rig::new();
    let question = Question::yes_for(u64::MAX);
    let error = given_up_while_awaiting(&rig, &question).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::Other);
    // Two asks before the child, at least one in the wait, and the no.
    assert!(question.asks() >= 4, "asked {}", question.asks());
    let child = rig.backend.child(0);
    // Returned with the child alive: no wait for its exit.
    assert!(!child.process.has_exited());
    assert_eq!(child.process.terminated(), 1);
    child.release();
    rig.backend.join_children();
    assert_eq!(child.process.terminated(), 1);
}

#[test]
fn an_open_not_wanted_at_its_start_starts_no_child() {
    let rig = Rig::new();
    let question = Question::yes_for(0);
    let error = rig.open_while(&question).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::Other);
    assert_eq!(question.asks(), 1);
    assert_eq!(rig.backend.starts(), 0);
}

#[test]
fn an_open_given_up_after_its_reservation_starts_no_child() {
    let rig = Rig::new();
    let question = Question::yes_for(1);
    let error = rig.open_while(&question).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::Other);
    assert_eq!(question.asks(), 2);
    assert_eq!(rig.backend.starts(), 0);
    // The reservation was given back: the next open starts.
    let (camera, _receivers) = rig.open();
    rig.finish(camera);
}

/// The open's question is asked inside the backend's start too (ADR-0032;
/// issue #1135): a no there gives the open up with `Other`, as `open_while`
/// says, not `ProcessNotStarted`. The no is said only once the start was
/// entered, so it is the start's ask that hears it, not the one before.
/// The return is taken by the counted spin; on a spin that runs out the
/// starts are opened so that the scope can join.
#[test]
fn an_open_given_up_during_its_start_is_other() {
    let rig = Rig::new();
    rig.backend.hold_starts();
    let question = Question::yes_for(u64::MAX);
    let (rig, question) = (&rig, &question);
    let error = thread::scope(|scope| {
        let (sent, returned) = std::sync::mpsc::channel();
        let opening = scope.spawn(move || {
            let _ = sent.send(rig.open_while(question).map(|_| ()));
        });
        rig.backend.wait_starts(1);
        question.say_no();
        rig.backend.poke_starts();
        let mut result = None;
        let spun = catch_unwind(AssertUnwindSafe(|| {
            spin_until("the open to return at the start's ask", || {
                result = returned.try_recv().ok();
                result.is_some()
            });
        }));
        if spun.is_err() {
            rig.backend.open_starts();
            rig.clock.advance(READY);
            let _ = opening.join();
            panic!("the open did not return at the start's ask");
        }
        opening.join().unwrap();
        result.unwrap().unwrap_err()
    });
    assert_eq!(kind(error), CaptureErrorKind::Other);
    assert!(rig.backend.children().is_empty());
    // The gate was given back: the next open starts.
    rig.backend.open_starts();
    let (camera, _receivers) = rig.open();
    rig.finish(camera);
}

/// The fake's own row: a poke makes a held start ask, and a yes keeps it
/// held (it asks again at the next poke and makes no child), so only a no
/// or `open_starts` ends the hold.
#[test]
fn a_held_start_that_is_not_asked_to_stop_stays_held() {
    let rig = Rig::new();
    rig.backend.hold_starts();
    let question = Question::yes_for(u64::MAX);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_while(&question));
        rig.backend.wait_starts(1);
        let before = question.asks();
        // Opened whatever the looks found, so that the scope can join.
        let looked = catch_unwind(AssertUnwindSafe(|| {
            for poke in 1..=2 {
                rig.backend.poke_starts();
                spin_until("the held start to ask", || question.asks() >= before + poke);
            }
            assert_eq!(question.asks(), before + 2);
            assert!(rig.backend.children().is_empty());
            assert_eq!(rig.backend.starts(), 1);
        }));
        rig.backend.open_starts();
        if let Err(panic) = looked {
            std::panic::resume_unwind(panic);
        }
        let (camera, _receivers) = opening.join().unwrap().unwrap();
        rig.finish(camera);
    });
}

#[test]
fn a_real_refusal_is_still_process_not_started_when_the_question_says_yes() {
    let rig = Rig::new();
    let (camera, _receivers) = rig.open();
    let question = Question::yes_for(u64::MAX);
    let error = rig.open_while(&question).unwrap_err();
    assert_eq!(kind(error), CaptureErrorKind::ProcessNotStarted);
    assert_eq!(question.asks(), 1);
    rig.finish(camera);
}

/// `Opened` is looked for before the question at every look: a no that
/// comes with `Opened` does not give the open up, and nothing asks after.
#[test]
fn the_question_is_not_asked_after_the_child_opened() {
    let rig = Rig::new();
    rig.backend.script([Script::NeverOpens]);
    let question = Question::yes_for(u64::MAX);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_while(&question));
        let child = rig.backend.child(0);
        child.system.wait_opens(1);
        child.host.wait_waits(1);
        let asked = question.asks();
        assert!(asked >= 3, "asked {asked}");
        question.say_no();
        assert_eq!(
            child.send(&Record::Opened { size: size() }),
            crate::process::seams::Put::Done
        );
        let (camera, _receivers) = opening.join().unwrap().unwrap();
        assert_eq!(question.asks(), asked);
        rig.finish(camera);
    });
}

#[test]
fn a_failed_open_leaves_an_ending_that_ends_when_its_child_exits() {
    let rig = Rig::new();
    rig.backend.script([Script::NeverOpens]);
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_with(WhenGone::NotFound).map(|_| ()));
        let child = rig.backend.child(0);
        child.process.ignore();
        child.system.wait_opens(1);
        child.host.wait_waits(1);
        rig.clock.advance(READY);
        let error = opening.join().unwrap().unwrap_err();
        assert_eq!(kind(error), CaptureErrorKind::Timeout);
    });
    let start = Instant::now();
    let mut ending = rig.capture.left_behind(start).expect("a child is left");
    assert_eq!(ending.state(start), EndState::Ending);
    rig.backend.child(0).release();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

#[test]
fn a_given_up_open_leaves_an_ending() {
    let rig = Rig::new();
    let question = Question::yes_for(u64::MAX);
    assert!(given_up_while_awaiting(&rig, &question).is_err());
    let start = Instant::now();
    let mut ending = rig.capture.left_behind(start).expect("a child is left");
    assert_eq!(ending.state(start), EndState::Ending);
    rig.backend.child(0).release();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

#[test]
fn a_dropped_cameras_child_is_left_behind() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    let shared = Arc::clone(&camera.shared);
    drop(camera);
    wait_finished(&shared);
    let start = Instant::now();
    let mut ending = rig.capture.left_behind(start).expect("a child is left");
    assert_eq!(ending.state(start), EndState::Ending);
    rig.backend.child(0).release();
    assert_eq!(ended(&mut *ending, start), How::Terminated);
    rig.backend.join_children();
}

/// Driven through the gate itself: a reservation held when `left_behind`
/// is asked, and the child it records afterwards (as a detached reader's
/// reopen would), are both awaited by the ending.
#[test]
fn a_child_recorded_after_the_ask_is_awaited() {
    let rig = Rig::new();
    let reservation = rig.capture.gate.reserve().unwrap();
    let start = Instant::now();
    let mut ending = rig
        .capture
        .left_behind(start)
        .expect("a start is in flight");
    let process = crate::process::fake::FakeProcess::on(Some(&rig.clock));
    process.ignore();
    let watch = Watch::new(process.clone());
    reservation.fill(9, Arc::clone(&watch));
    assert_eq!(ending.state(start), EndState::Ending);
    watch.terminate();
    assert_eq!(ending.state(start), EndState::Ending);
    process.release();
    assert_eq!(ending.state(start), EndState::Ended(How::Terminated));
}

#[test]
fn a_start_in_flight_is_not_ended() {
    let rig = Rig::new();
    rig.backend.hold_starts();
    thread::scope(|scope| {
        let opening = scope.spawn(|| rig.open_with(WhenGone::NotFound));
        rig.backend.wait_starts(1);
        let start = Instant::now();
        let mut ending = rig
            .capture
            .left_behind(start)
            .expect("a start is in flight");
        assert_eq!(ending.state(start), EndState::Ending);
        rig.backend.open_starts();
        let (camera, _receivers) = opening.join().unwrap().unwrap();
        // The open's child is alive now: still not ended.
        assert_eq!(ending.state(start), EndState::Ending);
        rig.finish(camera);
        assert_eq!(ending.state(start), EndState::Ended(How::Terminated));
    });
}

#[test]
fn an_ending_left_behind_is_not_ended_at_the_final_bound_while_a_child_lives() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers) = rig.open();
    drop(camera);
    let start = Instant::now();
    let mut ending = rig.capture.left_behind(start).expect("a child is left");
    let just_before = start + END_FINAL_BOUND - Duration::from_nanos(1);
    assert_eq!(ending.state(just_before), EndState::Ending);
    assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
    assert_eq!(
        ending.state(start + Duration::from_secs(60)),
        EndState::NotEnded
    );
    rig.backend.child(0).release();
    assert_eq!(
        ended(&mut *ending, start + END_FINAL_BOUND),
        How::Terminated
    );
    rig.backend.join_children();
}

#[test]
fn nothing_is_left_behind_when_no_child_lives() {
    let rig = Rig::new();
    let now = Instant::now();
    assert!(rig.capture.left_behind(now).is_none());
    rig.backend.script([Script::FailsStart]);
    assert!(rig.open_with(WhenGone::NotFound).is_err());
    assert!(rig.capture.left_behind(now).is_none());
    let (camera, _receivers) = rig.open();
    rig.finish(camera);
    assert!(rig.capture.left_behind(now).is_none());
}
