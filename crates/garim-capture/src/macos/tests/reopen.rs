// SPDX-License-Identifier: GPL-3.0-or-later
//! What decides a reopen (the delivering mark, the interruption, the
//! session serial) and the reopen itself, on never-started sessions with a
//! lookup that finds no device. No test opens a device.

use super::*;
use crate::capture::ActiveFormat;
use crate::macos::AvFoundationCamera;
use crate::macos::reopen::{Inner, State, cause_of, rank, reopen_acts};
use objc2_av_foundation::AVCaptureSessionInterruptionEndedNotification;

/// A BGRA picture the frame path publishes.
fn bgra() -> TestBuffer {
    let picture = bars(Layout::Bgra, size(64, 32), ColourRange::Full);
    packed_buffer(&picture.picture(), *b"BGRA")
}

/// Posts `name` from `object` with no user info.
fn post(name: &NSNotificationName, object: &AnyObject) {
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: a live name and object.
    unsafe { center.postNotificationName_object_userInfo(name, Some(object), None) };
}

fn post_interrupted(session: &AVCaptureSession) {
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureSessionWasInterruptedNotification },
        session,
    );
}

// --- the delivering mark, the interruption, the serial ----------------------

#[test]
fn an_error_marks_the_stream_as_not_delivering() {
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let test = bgra();
    assert!(!shared.delivering());
    on_pixel_buffer(&shared, &test.buffer, at(1));
    assert!(shared.delivering());
    shared.fail(other());
    assert!(!shared.delivering());
}

#[test]
fn a_timeout_marks_it_too() {
    let (shared, mut receivers) = new_hand_off(size(64, 32), NonZeroU8::MIN, no_device).unwrap();
    let test = bgra();
    on_pixel_buffer(&shared, &test.buffer, at(1));
    assert!(receivers[0].next_frame(Duration::ZERO).is_ok());
    assert!(shared.delivering());
    // Nothing waits: the receiver's wait ends empty and asks the hook.
    assert!(receivers[0].next_frame(Duration::ZERO).is_err());
    assert!(!shared.delivering());
}

#[test]
fn a_frame_after_the_mark_is_delivering() {
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let test = bgra();
    shared.fail(other());
    assert!(!shared.delivering());
    on_pixel_buffer(&shared, &test.buffer, at(1));
    assert!(shared.delivering());
}

#[test]
fn a_frame_clears_the_interruption() {
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    post_interrupted(&session);
    assert!(shared.interrupted());
    let test = bgra();
    on_pixel_buffer(&shared, &test.buffer, at(1));
    assert!(!shared.interrupted());
    parts.tear_down();
}

#[test]
fn the_end_of_an_interruption_clears_it() {
    let session = new_session();
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    parts.observers = observe(&session, None, &shared);
    post_interrupted(&session);
    assert!(shared.interrupted());
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureSessionInterruptionEndedNotification },
        &session,
    );
    assert!(!shared.interrupted());
    parts.tear_down();
}

/// A removed observer's block cannot be called from a test. The silence
/// check shows the serial instead: the hook reads the serial when it
/// starts, so the check that matters is the one under the device lock,
/// when a session began while the query ran. Its answer for the old
/// session (`NotFound`) is a plain finding; it must not mark the new
/// session's device as gone.
#[test]
fn a_block_of_an_old_session_does_nothing() {
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let old = shared.serial();
    shared.begin_session("new", 1);
    assert_eq!(check_silence(&shared, old), None);
    assert!(!shared.disconnected.load(Ordering::SeqCst));
    // The old check used the once-a-second query; let the next one query.
    shared.last_query.store(0, Ordering::Relaxed);
    // The current session's check does mark it: the lookup finds nothing.
    assert_eq!(
        check_silence(&shared, shared.serial()),
        Some(StageError::capture(CaptureErrorKind::NotFound))
    );
    assert!(shared.disconnected.load(Ordering::SeqCst));
}

// --- the rule -----------------------------------------------------------------

#[test]
fn reopen_acts_follows_its_table() {
    use ReopenCause::{Device, Permission, User};
    for cause in [Permission, Device, User] {
        for delivering in [false, true] {
            for interrupted in [false, true] {
                for disconnected in [false, true] {
                    let expected = !delivering && (cause == User || !interrupted || disconnected);
                    assert_eq!(
                        reopen_acts(cause, delivering, interrupted, disconnected),
                        expected,
                        "{cause:?} delivering {delivering} interrupted {interrupted} \
                         disconnected {disconnected}"
                    );
                }
            }
        }
    }
    // The rows the rule exists for, spelled out.
    assert!(!reopen_acts(User, true, false, false));
    assert!(reopen_acts(User, false, true, false));
    assert!(!reopen_acts(Device, false, true, false));
    assert!(reopen_acts(Device, false, true, true));
    assert!(!reopen_acts(Permission, false, true, false));
}

#[test]
fn the_strongest_cause_wins_the_merge() {
    use ReopenCause::{Device, Permission, User};
    assert!(rank(User) > rank(Device) && rank(Device) > rank(Permission));
    assert!(rank(Permission) > 0);
    for cause in [Permission, Device, User] {
        assert_eq!(cause_of(rank(cause)), Some(cause));
    }
    assert_eq!(cause_of(0), None);
}

// --- the recording lookup -------------------------------------------------------

/// What the recording lookup saw, and what it does when called.
struct Lookup {
    calls: Vec<(String, ReopenCause)>,
    /// Where the lookup publishes one frame, and the receiver it reads
    /// that frame's generation from.
    publish_into: Option<(Arc<Shared>, FrameReceiver)>,
    generations: Vec<garim_core::CaptureGeneration>,
    panic: bool,
    /// A `Shared` whose silence check the lookup runs once, recording the
    /// serial it ran under and its answer.
    check: Option<Arc<Shared>>,
    checked: Vec<(u64, Option<StageError>)>,
}

impl Lookup {
    const fn new() -> Lookup {
        Lookup {
            calls: Vec::new(),
            publish_into: None,
            generations: Vec::new(),
            panic: false,
            check: None,
            checked: Vec::new(),
        }
    }
}

static LOOKUP: Mutex<Lookup> = Mutex::new(Lookup::new());

fn lookup() -> MutexGuard<'static, Lookup> {
    LOOKUP.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Resets the record; the returned guard keeps other tests of this
/// process (`cargo test` runs them on threads) away from it.
fn recorder() -> MutexGuard<'static, ()> {
    let flag = open_flag();
    *lookup() = Lookup::new();
    flag
}

/// Publishes one frame where the record says and keeps its generation.
fn publish_and_record(record: &mut Lookup) {
    let Some((shared, receiver)) = record.publish_into.as_mut() else {
        return;
    };
    let test = bgra();
    on_pixel_buffer(shared, &test.buffer, at(9));
    if let Ok(frame) = receiver.next_frame(Duration::ZERO) {
        record.generations.push(frame.stamp().generation());
    }
}

/// The tests' lookup: records the call, publishes if asked, finds nothing.
fn recording(id: &str, cause: ReopenCause) -> Result<Option<Found>, StageError> {
    let mut record = lookup();
    record.calls.push((id.to_owned(), cause));
    if record.panic {
        drop(record);
        panic!("planted in the lookup");
    }
    publish_and_record(&mut record);
    if let Some(shared) = record.check.take() {
        // The check looks the device up through this lookup: unlock first.
        drop(record);
        let serial = shared.serial();
        let answer = check_silence(&shared, serial);
        lookup().checked.push((serial, answer));
    }
    Ok(None)
}

fn calls() -> Vec<(String, ReopenCause)> {
    lookup().calls.clone()
}

// --- the camera, with no device ------------------------------------------------

fn active() -> ActiveFormat {
    ActiveFormat {
        size: size(64, 32),
        code: *b"BGRA",
        min_fps: 30.0,
        max_fps: 30.0,
    }
}

/// A camera over a never-started session, its device id one of no device,
/// with the recording lookup and `consumers` receivers (no timeout hook,
/// so an empty wait is a plain timeout and never calls the lookup).
fn camera(
    consumers: u8,
    configure: impl FnOnce(&mut SessionParts),
) -> (AvFoundationCamera, Arc<Inner>, Vec<FrameReceiver>) {
    let (publisher, receivers) =
        hand_off(size(64, 32), NonZeroU8::new(consumers).unwrap(), None).unwrap();
    let shared = Arc::new(Shared::new(publisher, recording));
    shared.begin_session(NO_SUCH_DEVICE, 0);
    let session = new_session();
    let mut parts = SessionParts::new(session.clone(), Arc::clone(&shared), None);
    autoreleasepool(|_| parts.observers = observe(&session, None, &shared));
    configure(&mut parts);
    let state = State {
        parts: Some(parts),
        device: None,
        request: request(size(64, 32)),
        requested_code: *b"BGRA",
        active: active(),
    };
    let camera = AvFoundationCamera::from_state(state, shared);
    let inner = Arc::clone(&camera.inner);
    (camera, inner, receivers)
}

fn reopener(camera: &AvFoundationCamera) -> crate::capture::Reopen {
    AvFoundation.reopener(camera).unwrap()
}

/// Waits for every block queued on the camera's reopen queue.
fn flush(inner: &Inner) {
    inner.queue.exec_sync(|| {});
}

/// Holds the reopen queue with a block until the returned sender sends.
fn hold(inner: &Inner) -> std::sync::mpsc::Sender<()> {
    let (started, started_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    inner.queue.exec_async(move || {
        let _ = started.send(());
        let _ = release_rx.recv();
    });
    started_rx.recv().unwrap();
    release
}

fn not_found() -> StageError {
    StageError::capture(CaptureErrorKind::NotFound)
}

fn session_of(inner: &Inner) -> Retained<AVCaptureSession> {
    inner.lock().parts.as_ref().unwrap().session.clone()
}

// --- whether a reopen acts -------------------------------------------------------

#[test]
fn a_reopen_for_a_missing_device_fails_the_receivers_with_not_found() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(2, |_| {});
    let serial = inner.shared.serial();
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::User)]);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(not_found()));
    }
    // Nothing was found, so no session began.
    assert_eq!(inner.shared.serial(), serial);
    assert!(!inner.shared.delivering());
}

#[test]
fn a_reopen_while_delivering_does_nothing() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    let test = bgra();
    on_pixel_buffer(&inner.shared, &test.buffer, at(1));
    let serial = inner.shared.serial();
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert!(calls().is_empty());
    assert_eq!(inner.shared.serial(), serial);
    assert!(receivers[0].next_frame(Duration::ZERO).is_ok());
}

#[test]
fn a_device_reopen_during_an_interruption_does_nothing() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    let busy = StageError::capture(CaptureErrorKind::Busy);
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(busy));
    let serial = inner.shared.serial();
    reopener(&camera)(ReopenCause::Device);
    reopener(&camera)(ReopenCause::Permission);
    flush(&inner);
    assert!(calls().is_empty());
    assert_eq!(inner.shared.serial(), serial);
    // Nothing was put: an empty wait is a plain timeout.
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(StageError::capture(CaptureErrorKind::Timeout))
    );
}

#[test]
fn a_device_reopen_for_a_disconnected_camera_acts_during_an_interruption() {
    let _flag = recorder();
    let device = NSObject::new();
    let (camera, inner, mut receivers) = camera(1, |parts| {
        let shared = Arc::clone(&parts.shared);
        let session = parts.session.clone();
        autoreleasepool(|_| parts.observers = observe(&session, Some(&device), &shared));
    });
    post_interrupted(&session_of(&inner));
    // SAFETY: AVFoundation's constant string.
    post(
        unsafe { AVCaptureDeviceWasDisconnectedNotification },
        &device,
    );
    assert!(inner.shared.interrupted() && inner.shared.disconnected.load(Ordering::SeqCst));
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::Device)]);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
}

#[test]
fn a_user_reopen_during_an_interruption_acts() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::User)]);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
    // The failed reopen left the session stopped, which is not interrupted.
    assert!(!inner.shared.interrupted());
}

// --- the queue and the handle ------------------------------------------------------

#[test]
fn requests_while_one_is_queued_count_as_one() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let reopen = reopener(&camera);
    let release = hold(&inner);
    for _ in 0..3 {
        reopen(ReopenCause::Device);
    }
    release.send(()).unwrap();
    flush(&inner);
    assert_eq!(calls().len(), 1);
}

#[test]
fn the_strongest_cause_of_merged_requests_is_used() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let reopen = reopener(&camera);
    let release = hold(&inner);
    reopen(ReopenCause::Permission);
    reopen(ReopenCause::User);
    reopen(ReopenCause::Device);
    release.send(()).unwrap();
    flush(&inner);
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::User)]);
}

/// The call is made on a helper thread so that a handle that blocked fails
/// the test after five seconds instead of hanging it.
#[test]
fn a_reopen_never_blocks_its_caller() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let reopen = reopener(&camera);
    let release = hold(&inner);
    let (done, done_rx) = std::sync::mpsc::channel();
    let caller = std::thread::spawn(move || {
        reopen(ReopenCause::User);
        let _ = done.send(());
    });
    let returned = done_rx.recv_timeout(Duration::from_secs(5)).is_ok();
    release.send(()).unwrap();
    caller.join().unwrap();
    assert!(returned, "the handle waited for the queue");
    flush(&inner);
    assert_eq!(calls().len(), 1);
}

// --- the close -------------------------------------------------------------------

#[test]
fn a_reopen_after_the_camera_dropped_opens_nothing() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    let reopen = reopener(&camera);
    drop(camera);
    // The test still holds the camera's state, so the handle reaches it
    // and must stop at the closed flag.
    reopen(ReopenCause::User);
    flush(&inner);
    assert!(calls().is_empty());
    assert!(inner.lock().parts.is_none());
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(other()));
    drop(inner);
    reopen(ReopenCause::User);
}

/// A reopen held at the pause point (past its `closed` check, under the
/// lock) while the camera drops on another thread. Not flaky: the only
/// timing is a bounded wait (100 ms) for something a correct close never
/// does, return while the reopen is held; a slow machine can only make
/// that wait pass.
#[test]
fn a_reopen_in_flight_when_the_camera_drops_ends_closed() {
    use std::sync::mpsc;
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    let (arrived, arrived_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let pause: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        let _ = arrived.send(());
        let _ = release_rx.lock().unwrap().recv();
    });
    assert!(inner.pause.set(pause).is_ok());
    reopener(&camera)(ReopenCause::User);
    arrived_rx.recv().unwrap();
    let (done, done_rx) = mpsc::channel();
    let closer = std::thread::spawn(move || {
        drop(camera);
        let _ = done.send(());
    });
    let early = done_rx.recv_timeout(Duration::from_millis(100)).is_ok();
    release.send(()).unwrap();
    closer.join().unwrap();
    assert!(!early, "the camera closed while a reopen was running");
    assert_eq!(calls().len(), 1, "the held reopen went on");
    assert!(inner.lock().parts.is_none());
    for _ in 0..2 {
        assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(other()));
    }
}

#[test]
fn a_panicking_reopen_still_closes_on_drop() {
    let _flag = recorder();
    lookup().panic = true;
    let guard = OpenGuard::acquire().unwrap();
    let (camera, inner, mut receivers) = camera(1, |parts| parts.open_guard = Some(guard));
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert!(inner.state.is_poisoned());
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(other()));
    // The panicking run ended: a later request runs again.
    lookup().panic = false;
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls().len(), 2);
    drop(camera);
    assert!(inner.lock().parts.is_none());
    // Closed, not one error: every later call says `Other`.
    for _ in 0..2 {
        assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(other()));
    }
    assert!(OpenGuard::acquire().is_ok());
}

// --- generations and the receivers --------------------------------------------------

#[test]
fn the_first_frame_after_a_reopen_has_a_new_generation() {
    let _flag = recorder();
    let (camera, inner, receivers) = camera(1, |_| {});
    let receiver = receivers.into_iter().next().unwrap();
    lookup().publish_into = Some((Arc::clone(&inner.shared), receiver));
    publish_and_record(&mut lookup());
    inner.shared.mark_not_delivering();
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    let generations = std::mem::take(&mut lookup().generations);
    assert_eq!(generations.len(), 2);
    assert_ne!(generations[0], generations[1]);
    lookup().publish_into = None;
}

/// A frame callback still running on the capture queue when the reopen
/// starts publishes during the drain. It must land in the old generation:
/// the reset comes after the drain. The callback publishes only once the
/// reopen has cleared the output's delegate (the step just before the
/// drain), so with the reset before the drain its frame would land after
/// the reset, in the new session's generation. No timing decides it: the
/// wait for the cleared delegate is bounded only to fail instead of hang.
#[test]
fn nothing_published_before_the_drain_can_join_the_new_generation() {
    use std::sync::mpsc;
    let _flag = recorder();
    // SAFETY: a plain constructor.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let (camera, inner, receivers) = camera(1, |parts| {
        let shared = Arc::clone(&parts.shared);
        parts.delegate = Some(set_delegate(&output, &shared));
    });
    let receiver = receivers.into_iter().next().unwrap();
    lookup().publish_into = Some((Arc::clone(&inner.shared), receiver));
    let (go, go_rx) = mpsc::channel::<()>();
    let capture_queue = capture_queue_of(&inner);
    capture_queue.exec_async(move || {
        let _ = go_rx.recv();
        publish_and_record(&mut lookup());
    });
    reopener(&camera)(ReopenCause::User);
    wait_for_cleared_delegate(&output);
    go.send(()).unwrap();
    flush(&inner);
    let generations = std::mem::take(&mut lookup().generations);
    assert_eq!(
        generations.len(),
        2,
        "the callback and the lookup each published"
    );
    assert_ne!(generations[0], generations[1]);
    lookup().publish_into = None;
}

fn capture_queue_of(inner: &Inner) -> dispatch2::DispatchRetained<dispatch2::DispatchQueue> {
    let state = inner.lock();
    let parts = state.parts.as_ref().unwrap();
    parts.delegate.as_ref().unwrap().queue.clone()
}

/// Waits, at most about ten seconds, until `output` has no delegate.
fn wait_for_cleared_delegate(output: &AVCaptureVideoDataOutput) {
    let (_never, tick) = std::sync::mpsc::channel::<()>();
    for _ in 0..10_000 {
        // SAFETY: a getter on a live output.
        if unsafe { output.sampleBufferDelegate() }.is_none() {
            return;
        }
        let _ = tick.recv_timeout(Duration::from_millis(1));
    }
    panic!("the reopen never cleared the delegate");
}

#[test]
fn the_publisher_outlives_a_reopen() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(2, |_| {});
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    for next in take_all(&mut receivers) {
        assert_eq!(next.err(), Some(not_found()));
    }
    let test = bgra();
    on_pixel_buffer(&inner.shared, &test.buffer, at(1));
    for next in take_all(&mut receivers) {
        assert!(next.is_ok());
    }
    assert!(inner.lock().parts.is_some());
}

#[test]
fn the_timeout_hook_follows_the_device_a_session_begins_with() {
    let _flag = recorder();
    let (shared, mut receivers) = new_hand_off(size(64, 32), NonZeroU8::MIN, recording).unwrap();
    shared.begin_session("first", 1);
    shared.begin_session("chosen", 2);
    assert_eq!(shared.device(), ("chosen".to_owned(), 2));
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
    assert_eq!(calls(), [("chosen".to_owned(), ReopenCause::Device)]);
}

#[test]
fn a_refused_picture_marks_the_stream_as_not_delivering() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    let good = bgra();
    on_pixel_buffer(&inner.shared, &good.buffer, at(1));
    assert!(inner.shared.delivering());
    // 30x30 has no centred crop to the 64x32 output: the publisher refuses
    // it with `FormatNotOffered`, through its own `fail`.
    let small = bars(Layout::Bgra, size(30, 30), ColourRange::Full);
    let refused = packed_buffer(&small.picture(), *b"BGRA");
    on_pixel_buffer(&inner.shared, &refused.buffer, at(2));
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(StageError::capture(CaptureErrorKind::FormatNotOffered))
    );
    assert!(!inner.shared.delivering());
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls().len(), 1);
}

/// Holds every reopen pass at the pause point until the returned sender is
/// dropped; the receiver hears of each arrival. Dropping (not sending)
/// releases every later pass too, so a pass a wrong version adds cannot
/// hang the test.
fn pause_until_released(
    inner: &Inner,
) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
    let (arrived, arrived_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let pause: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        let _ = arrived.send(());
        let _ = release_rx.lock().unwrap().recv();
    });
    assert!(inner.pause.set(pause).is_ok());
    (arrived_rx, release)
}

#[test]
fn a_request_during_a_running_reopen_joins_it() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let reopen = reopener(&camera);
    let (arrived, release) = pause_until_released(&inner);
    reopen(ReopenCause::User);
    arrived.recv().unwrap();
    reopen(ReopenCause::User);
    reopen(ReopenCause::Device);
    drop(release);
    flush(&inner);
    flush(&inner);
    assert_eq!(calls().len(), 1);
}

#[test]
fn a_stronger_request_during_a_reopen_that_did_nothing_runs_after_it() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    let reopen = reopener(&camera);
    let (arrived, release) = pause_until_released(&inner);
    // A device's request during an interruption does nothing.
    reopen(ReopenCause::Device);
    arrived.recv().unwrap();
    reopen(ReopenCause::User);
    drop(release);
    flush(&inner);
    flush(&inner);
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::User)]);
}

/// The lookup runs before the new session begins: a silence check made
/// during it belongs to the old session, never to the one about to start.
#[test]
fn the_lookup_runs_before_the_new_session_begins() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let before = inner.shared.serial();
    lookup().check = Some(Arc::clone(&inner.shared));
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    let checked = std::mem::take(&mut lookup().checked);
    assert_eq!(checked, [(before, Some(not_found()))]);
}

/// A failed reopen stops the session, so neither the interruption's end
/// nor a frame can arrive to clear the flag; a later request of another
/// cause must still act.
#[test]
fn a_permission_reopen_after_a_failed_user_reopen_during_an_interruption_acts() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    let reopen = reopener(&camera);
    reopen(ReopenCause::User);
    flush(&inner);
    reopen(ReopenCause::Permission);
    flush(&inner);
    assert_eq!(
        calls(),
        [
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::User),
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::Permission),
        ]
    );
}
