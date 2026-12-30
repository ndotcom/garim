// SPDX-License-Identifier: GPL-3.0-or-later
//! What decides a reopen (the delivering mark, the interruption, the
//! session serial) and the reopen itself, on never-started sessions with a
//! lookup that finds no device. No test opens a device.

use std::sync::OnceLock;

use super::*;
use crate::capture::{ActiveFormat, WhenGone};
use crate::macos::reopen::{
    Acted, Inner, State, WARM_UP, cause_of, find_cause, rank, reopen_acts, reopening,
};
use crate::macos::{AvFoundationCamera, ChildAvFoundation};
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
    let (shared, mut receivers) =
        new_hand_off(size(64, 32), NonZeroU8::MIN, no_device, None).unwrap();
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
                    for warming in [false, true] {
                        let expected = !delivering
                            && (!warming || disconnected)
                            && (cause == User || !interrupted || disconnected);
                        assert_eq!(
                            reopen_acts(cause, delivering, interrupted, disconnected, warming),
                            expected,
                            "{cause:?} delivering {delivering} interrupted {interrupted} \
                             disconnected {disconnected} warming {warming}"
                        );
                    }
                }
            }
        }
    }
    // The rows the rule exists for, spelled out.
    assert!(!reopen_acts(User, true, false, false, false));
    assert!(reopen_acts(User, false, true, false, false));
    assert!(!reopen_acts(Device, false, true, false, false));
    assert!(reopen_acts(Device, false, true, true, false));
    assert!(!reopen_acts(Permission, false, true, false, false));
}

/// A session a reopen started is not torn down by a request made inside
/// its warm-up, whatever the cause; a device known to be gone overrides it.
#[test]
fn a_request_during_a_warm_up_does_nothing() {
    use ReopenCause::{Device, Permission, User};
    for cause in [Permission, Device, User] {
        assert!(!reopen_acts(cause, false, false, false, true), "{cause:?}");
        assert!(reopen_acts(cause, false, false, false, false), "{cause:?}");
        assert!(reopen_acts(cause, false, false, true, true), "{cause:?}");
    }
}

// --- the fact: a reopen is under way --------------------------------------------

fn acted(published: u64, failed: u64, began: u64) -> Option<Acted> {
    Some(Acted {
        published,
        failed,
        began: at(began),
    })
}

#[test]
fn the_fact_follows_its_table() {
    let warm_up = u64::try_from(WARM_UP.as_millis()).unwrap();
    // A request queued or running, with no bound.
    assert!(reopening(true, None, 0, 0, at(1_000_000)));
    assert!(reopening(true, acted(1, 1, 0), 9, 9, at(1_000_000)));
    // None acted. (A failed restart leaves an older value, which its
    // reset and its error have moved `failed` past: the "an error" row.)
    assert!(!reopening(false, None, 0, 0, at(0)));
    // Acted, unanswered, inside the warm-up.
    assert!(reopening(false, acted(3, 2, 100), 3, 2, at(100)));
    assert!(reopening(
        false,
        acted(3, 2, 100),
        3,
        2,
        at(100 + warm_up - 1)
    ));
    // A frame handed over; an error.
    assert!(!reopening(false, acted(3, 2, 100), 4, 2, at(101)));
    assert!(!reopening(false, acted(3, 2, 100), 3, 3, at(101)));
    // The bound passed with neither.
    assert!(!reopening(false, acted(3, 2, 100), 3, 2, at(100 + warm_up)));
}

/// A receiver's timeout moves neither count, so a silence shorter than the
/// warm-up leaves the fact standing; the bound alone ends it.
#[test]
fn reopening_survives_timeouts_shorter_than_the_warm_up() {
    let (shared, mut receivers) =
        new_hand_off(size(64, 32), NonZeroU8::MIN, no_device, None).unwrap();
    shared.note_acted(shared.reset_and_count(), at(1000));
    let _ = receivers[0].next_frame(Duration::ZERO);
    for _ in 0..3 {
        assert!(receivers[0].next_frame(Duration::ZERO).is_err());
    }
    let warm_up = u64::try_from(WARM_UP.as_millis()).unwrap();
    assert!(shared.acted_unanswered(at(1000 + warm_up - 1)));
    assert!(!shared.acted_unanswered(at(1000 + warm_up)));
}

/// The silence check's load of `published` can be stale by the time it
/// writes the mark (the capture side published and failed in between); the
/// mark must not move back to it, or the ended stream reads as delivering.
#[test]
fn a_stale_silence_check_never_moves_the_mark_back() {
    let (shared, _receivers) = new_shared(size(64, 32), 1);
    let test = bgra();
    on_pixel_buffer(&shared, &test.buffer, at(1));
    on_pixel_buffer(&shared, &test.buffer, at(2));
    shared.fail(other());
    shared.mark_at(0);
    assert!(!shared.delivering());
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
    /// A getter the lookup calls, recording its answers.
    probe: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    probed: Vec<bool>,
    /// The answer of every call made for `User`, after it is recorded.
    user_answer: Option<StageError>,
    /// The answer of the first call, whatever its cause; taken by it.
    first_answer: Option<StageError>,
    /// Panic in every call made for `User`, after it is recorded.
    panic_on_user: bool,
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
            probe: None,
            probed: Vec::new(),
            user_answer: None,
            first_answer: None,
            panic_on_user: false,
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
    if record.panic || (record.panic_on_user && cause == ReopenCause::User) {
        drop(record);
        panic!("planted in the lookup");
    }
    if let Some(answer) = record.first_answer.take() {
        return Err(answer);
    }
    if let (Some(answer), ReopenCause::User) = (record.user_answer, cause) {
        return Err(answer);
    }
    publish_and_record(&mut record);
    if let Some(probe) = record.probe.take() {
        record.probed.push(probe());
    }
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
    let shared = Arc::new(Shared::new(publisher, recording, None));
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

fn reopener(camera: &AvFoundationCamera) -> Box<dyn Fn(ReopenCause) + Send> {
    AvFoundation.reopener(camera).unwrap().ask
}

/// The camera's "a reopen is under way" getter.
fn fact(camera: &AvFoundationCamera) -> Arc<dyn Fn() -> bool + Send + Sync> {
    AvFoundation.reopener(camera).unwrap().reopening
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
    assert!(!fact(&camera)());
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
    let (shared, mut receivers) =
        new_hand_off(size(64, 32), NonZeroU8::MIN, recording, None).unwrap();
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

// --- the fact through the camera's getter ------------------------------------------

/// A session that began after any clock reading: inside the warm-up
/// whatever the clock says, since a reading earlier than `began` counts as
/// inside ([`reopening`]).
const STILL_WARMING: CaptureTime = CaptureTime::from_duration(Duration::MAX);

/// A session that began at the clock's origin: the getter's clock (time
/// since boot) is past the warm-up on any machine that runs the tests.
const LONG_AGO: CaptureTime = CaptureTime::from_duration(Duration::ZERO);

/// Records an acting reopen's baseline as `act` does once `start_device`
/// returned `Ok`, with its session begun at `began`. That return is the
/// one step no test can reach without a device; the hands-on row is still
/// to show it end to end.
fn note_acted(inner: &Inner, began: CaptureTime) {
    inner
        .shared
        .note_acted(inner.shared.reset_and_count(), began);
}

#[test]
fn a_request_reads_as_reopening_at_once() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let reopening = fact(&camera);
    assert!(!reopening());
    let release = hold(&inner);
    reopener(&camera)(ReopenCause::User);
    assert!(reopening(), "queued, not yet run");
    release.send(()).unwrap();
    flush(&inner);
}

#[test]
fn a_reopen_that_fails_ends_the_fact() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    lookup().probe = Some(fact(&camera));
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls().len(), 1, "the run acted");
    assert_eq!(lookup().probed, [true], "under way inside the lookup");
    assert!(!fact(&camera)());
}

#[test]
fn a_request_that_is_not_needed_ends_the_fact() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let test = bgra();
    on_pixel_buffer(&inner.shared, &test.buffer, at(1));
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert!(calls().is_empty());
    assert!(!fact(&camera)());
}

#[test]
fn the_getter_does_not_wait_for_a_running_reopen() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let (arrived, release) = pause_until_released(&inner);
    reopener(&camera)(ReopenCause::User);
    arrived.recv().unwrap();
    let reopening = fact(&camera);
    let (answer, answer_rx) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let _ = answer.send(reopening());
    });
    let answered = answer_rx.recv_timeout(Duration::from_secs(5));
    drop(release);
    reader.join().unwrap();
    flush(&inner);
    assert_eq!(answered, Ok(true), "the getter waited for the run");
}

#[test]
fn a_frame_after_a_reopen_clears_reopening() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    note_acted(&inner, STILL_WARMING);
    assert!(fact(&camera)());
    let test = bgra();
    on_pixel_buffer(&inner.shared, &test.buffer, at(1));
    assert!(!fact(&camera)());
}

#[test]
fn a_refused_picture_after_a_reopen_clears_reopening() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    note_acted(&inner, STILL_WARMING);
    assert!(fact(&camera)());
    let small = bars(Layout::Bgra, size(30, 30), ColourRange::Full);
    let refused = packed_buffer(&small.picture(), *b"BGRA");
    on_pixel_buffer(&inner.shared, &refused.buffer, at(1));
    assert!(!fact(&camera)());
}

#[test]
fn a_closed_camera_is_not_reopening() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    note_acted(&inner, STILL_WARMING);
    let reopening = fact(&camera);
    assert!(reopening());
    drop(camera);
    assert!(!reopening());
}

#[test]
fn a_request_inside_the_warm_up_does_nothing_and_after_it_acts() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    note_acted(&inner, STILL_WARMING);
    for cause in [
        ReopenCause::Permission,
        ReopenCause::Device,
        ReopenCause::User,
    ] {
        reopener(&camera)(cause);
        flush(&inner);
    }
    assert!(calls().is_empty(), "a request tore a starting session down");
    note_acted(&inner, LONG_AGO);
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls().len(), 1);
}

#[test]
fn a_device_retry_after_an_unplug_acts_during_a_warm_up() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    assert!(inner.shared.note_disconnected(inner.shared.serial()));
    for cause in [ReopenCause::Device, ReopenCause::User] {
        note_acted(&inner, STILL_WARMING);
        reopener(&camera)(cause);
        flush(&inner);
    }
    assert_eq!(
        calls(),
        [
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::Device),
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::User),
        ]
    );
}

/// The drop's first step makes the fact `false`, even while a run it waits
/// for is still under way (its cause not yet cleared). The waits are
/// bounded only to turn a hang into a failure; no timing decides the
/// result.
#[test]
fn a_camera_whose_drop_has_begun_is_not_reopening() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let reopening = fact(&camera);
    let (arrived, release) = pause_until_released(&inner);
    reopener(&camera)(ReopenCause::User);
    arrived.recv().unwrap();
    assert!(reopening(), "a running reopen reads as under way");
    let closer = std::thread::spawn(move || drop(camera));
    wait_until(|| inner.closed.load(Ordering::SeqCst));
    let during_drop = reopening();
    drop(release);
    closer.join().unwrap();
    assert!(!during_drop, "the drop had begun");
}

/// Waits, at most about ten seconds, until `done` holds.
fn wait_until(done: impl Fn() -> bool) {
    let (_never, tick) = std::sync::mpsc::channel::<()>();
    for _ in 0..10_000 {
        if done() {
            return;
        }
        let _ = tick.recv_timeout(Duration::from_millis(1));
    }
    panic!("the condition never held");
}

// --- requests that arrive as a run clears its request ----------------------------

/// Sets the reopen's `before_clear` hook to run `script(n, ask)` at its
/// `n`th call (0-based), `ask` being the camera's request half; returns
/// the count of calls. The hook lives in `Inner`, so the script holds the
/// camera's state only weakly (`Weak<Inner>`, `Arc<Shared>`, the `fact`
/// half), never an `Arc<Inner>`.
fn on_clear(
    camera: &AvFoundationCamera,
    script: impl Fn(usize, &dyn Fn(ReopenCause)) + Send + Sync + 'static,
) -> Arc<AtomicUsize> {
    let ask = Mutex::new(reopener(camera));
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    let hook: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        let n = counted.fetch_add(1, Ordering::SeqCst);
        let ask = ask.lock().unwrap_or_else(PoisonError::into_inner);
        script(n, &*ask);
    });
    assert!(camera.inner.before_clear.set(hook).is_ok());
    count
}

/// Hook call 0 (the declined `Device` run, after its last read of the
/// cause) records the fact, then asks `User`. The user's request must run.
#[test]
fn a_stronger_request_after_the_last_read_of_a_declined_pass_runs() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    let recorded = Arc::new(OnceLock::new());
    let (seen, reopening) = (Arc::clone(&recorded), fact(&camera));
    on_clear(&camera, move |n, ask| {
        if n == 0 {
            let _ = seen.set(reopening());
            ask(ReopenCause::User);
        }
    });
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    flush(&inner);
    assert_eq!(recorded.get(), Some(&true), "the hook ran before the clear");
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::User)]);
    assert!(!fact(&camera)());
}

/// Hook call 0 (the declined `Permission` run) records the fact and asks
/// `Device`; call 1 (the declined `Device` run) asks `User`. The user's
/// request runs, once.
#[test]
fn three_ranks_arriving_after_each_last_read_end_with_the_strongest() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    let recorded = Arc::new(OnceLock::new());
    let (seen, reopening) = (Arc::clone(&recorded), fact(&camera));
    on_clear(&camera, move |n, ask| match n {
        0 => {
            let _ = seen.set(reopening());
            ask(ReopenCause::Device);
        }
        1 => ask(ReopenCause::User),
        _ => {}
    });
    reopener(&camera)(ReopenCause::Permission);
    for _ in 0..3 {
        flush(&inner);
    }
    assert_eq!(recorded.get(), Some(&true), "the hook ran before the clear");
    assert_eq!(calls(), [(NO_SUCH_DEVICE.to_owned(), ReopenCause::User)]);
    assert!(!fact(&camera)());
}

/// Hook call 0 (the declined `Device` run) asks `User`, then sets
/// `closed` as a drop's first step does; call 1 (the `User` run, stopped
/// at `closed`) does nothing. The user's run must still happen, and open
/// nothing.
#[test]
fn a_drop_during_a_later_block_opens_nothing() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    inner.shared.note_interrupted();
    let weak = Arc::downgrade(&inner);
    let count = on_clear(&camera, move |n, ask| {
        if n == 0 {
            ask(ReopenCause::User);
            if let Some(inner) = weak.upgrade() {
                inner.closed.store(true, Ordering::SeqCst);
            }
        }
    });
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    flush(&inner);
    assert_eq!(count.load(Ordering::SeqCst), 2, "the user's run ran");
    assert!(calls().is_empty());
    drop(camera);
    assert!(inner.lock().parts.is_none());
}

/// Hook call 0 (the declined `Device` run) marks the device gone, then
/// asks `Device` again. A request of equal rank after the last read is
/// dropped with the run (the stated limit): nothing runs.
#[test]
fn an_equal_cause_after_a_declined_read_is_dropped_with_it() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    post_interrupted(&session_of(&inner));
    let shared = Arc::clone(&inner.shared);
    on_clear(&camera, move |n, ask| {
        if n == 0 {
            let _ = shared.note_disconnected(shared.serial());
            ask(ReopenCause::Device);
        }
    });
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    flush(&inner);
    assert!(calls().is_empty());
    assert!(!fact(&camera)());
}

/// Hook call 0 (the `Device` run, which acted) asks `User`, which joins
/// it. A later `Permission` request must run as `Permission`, not as the
/// joined `User`.
#[test]
fn a_request_joined_by_a_pass_that_acted_leaves_no_rank_behind() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    on_clear(&camera, move |n, ask| {
        if n == 0 {
            ask(ReopenCause::User);
        }
    });
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    flush(&inner);
    reopener(&camera)(ReopenCause::Permission);
    flush(&inner);
    assert_eq!(
        calls(),
        [
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::Device),
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::Permission),
        ]
    );
    assert!(!fact(&camera)());
}

/// A `Device` pass whose lookup panics; during it, under the state lock
/// at the pause point, a `User` request merges (the pause asks once and
/// takes no other lock). The panic's clear drops the joined `User` with
/// the pass, so a later `Permission` request runs as `Permission`.
#[test]
fn a_request_during_a_panicking_pass_leaves_no_rank_behind() {
    let _flag = recorder();
    lookup().panic = true;
    let (camera, inner, _receivers) = camera(1, |_| {});
    let once = Mutex::new(Some(reopener(&camera)));
    let pause: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        let ask = once.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(ask) = ask {
            ask(ReopenCause::User);
        }
    });
    assert!(inner.pause.set(pause).is_ok());
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    flush(&inner);
    assert!(!fact(&camera)());
    lookup().panic = false;
    reopener(&camera)(ReopenCause::Permission);
    flush(&inner);
    assert_eq!(
        calls(),
        [
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::Device),
            (NO_SUCH_DEVICE.to_owned(), ReopenCause::Permission),
        ]
    );
}

// --- a request that joins a pass before its lookup answers ------------------------

/// Sets the reopen's pause (inside a pass, before its lookup) to count its
/// calls and, at the first, ask `joined` once. The pause holds the request
/// half in a `Mutex` and takes no other lock.
fn pause_asking(camera: &AvFoundationCamera, joined: Option<ReopenCause>) -> Arc<AtomicUsize> {
    let once = Mutex::new(joined.map(|cause| (reopener(camera), cause)));
    let count = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&count);
    let pause: Box<dyn Fn() + Send + Sync> = Box::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let ask = once.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some((ask, cause)) = ask {
            ask(cause);
        }
    });
    assert!(camera.inner.pause.set(pause).is_ok());
    count
}

/// Makes the first lookup ask `User` while it runs and, when `close`, then
/// set `closed` as a drop's first step does. The probe holds the request
/// half in a `Mutex` and the camera's state only weakly.
fn probe_asking_user(camera: &AvFoundationCamera, close: bool) {
    let ask = Mutex::new(reopener(camera));
    let weak = Arc::downgrade(&camera.inner);
    lookup().probe = Some(Arc::new(move || {
        (ask.lock().unwrap_or_else(PoisonError::into_inner))(ReopenCause::User);
        if close && let Some(inner) = weak.upgrade() {
            inner.closed.store(true, Ordering::SeqCst);
        }
        true
    }));
}

fn looked_up(causes: &[ReopenCause]) -> Vec<(String, ReopenCause)> {
    causes
        .iter()
        .map(|&cause| (NO_SUCH_DEVICE.to_owned(), cause))
        .collect()
}

/// Two flushes: the joined request's own block lands behind the first, and
/// a second pass, which a wrong version could run there, would show.
fn flush_twice(inner: &Inner) {
    flush(inner);
    flush(inner);
}

/// One pass, two lookups: a second pass would also give `[Device, User]`,
/// so the pause count tells them apart. The second `None` begins no
/// session and is what the receivers get.
#[test]
fn a_user_request_that_joins_a_device_pass_keeps_its_fall_back() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera(1, |_| {});
    let serial = inner.shared.serial();
    let passes = pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(
        calls(),
        looked_up(&[ReopenCause::Device, ReopenCause::User])
    );
    assert_eq!(passes.load(Ordering::SeqCst), 1);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
    assert_eq!(inner.shared.serial(), serial);
}

/// The user's request lands inside the first lookup: the merged cause is
/// read after that lookup answered, not before it.
#[test]
fn a_user_request_made_during_a_device_lookup_keeps_its_fall_back() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let passes = pause_asking(&camera, None);
    probe_asking_user(&camera, false);
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(lookup().probed, [true]);
    assert_eq!(
        calls(),
        looked_up(&[ReopenCause::Device, ReopenCause::User])
    );
    assert_eq!(passes.load(Ordering::SeqCst), 1);
}

#[test]
fn the_second_lookups_answer_is_the_one_reported() {
    let _flag = recorder();
    let busy = StageError::capture(CaptureErrorKind::Busy);
    lookup().user_answer = Some(busy);
    let (camera, inner, mut receivers) = camera(1, |_| {});
    pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(busy));
}

#[test]
fn a_device_pass_nobody_joined_asks_once() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    let passes = pause_asking(&camera, None);
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(passes.load(Ordering::SeqCst), 1);
}

/// Only the user's request changes what the lookup may open.
#[test]
fn a_device_request_that_joins_a_permission_pass_adds_no_lookup() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    pause_asking(&camera, Some(ReopenCause::Device));
    reopener(&camera)(ReopenCause::Permission);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Permission]));
}

#[test]
fn a_user_request_that_joins_a_permission_pass_keeps_its_fall_back() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Permission);
    flush_twice(&inner);
    assert_eq!(
        calls(),
        looked_up(&[ReopenCause::Permission, ReopenCause::User])
    );
}

/// The user's request merges inside the first lookup, just before the
/// drop's first step: a camera whose drop has begun looks nothing up.
#[test]
fn a_user_request_merged_as_the_camera_closes_adds_no_lookup() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera(1, |_| {});
    probe_asking_user(&camera, true);
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    drop(camera);
    assert!(inner.lock().parts.is_none());
}

/// Guards the contract of the lookup's type: an error is reported as it
/// is, with no second lookup, even with the user's request joined. (The
/// product's lookup never returns `Err` today.)
#[test]
fn an_error_from_the_first_lookup_gets_no_second() {
    let _flag = recorder();
    let busy = StageError::capture(CaptureErrorKind::Busy);
    lookup().first_answer = Some(busy);
    let (camera, inner, mut receivers) = camera(1, |_| {});
    pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(busy));
}

#[test]
fn a_panic_in_the_second_lookup_fails_the_receivers() {
    let _flag = recorder();
    lookup().panic_on_user = true;
    let (camera, inner, mut receivers) = camera(1, |_| {});
    pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(
        calls(),
        looked_up(&[ReopenCause::Device, ReopenCause::User])
    );
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(other()));
    assert!(!fact(&camera)());
}

// --- a camera opened with `WhenGone::NotFound` ------------------------------------

#[test]
fn find_cause_follows_its_table() {
    use ReopenCause::{Device, Permission, User};
    for (cause, when_gone, asked) in [
        (User, WhenGone::OpenDefault, User),
        (Device, WhenGone::OpenDefault, Device),
        (Permission, WhenGone::OpenDefault, Permission),
        (User, WhenGone::NotFound, Device),
        (Device, WhenGone::NotFound, Device),
        (Permission, WhenGone::NotFound, Permission),
    ] {
        assert_eq!(
            find_cause(cause, when_gone),
            asked,
            "{cause:?} {when_gone:?}"
        );
    }
}

/// [`camera`], with the stored request asking that a gone camera stays
/// not found.
fn camera_not_found(consumers: u8) -> (AvFoundationCamera, Arc<Inner>, Vec<FrameReceiver>) {
    let (camera, inner, receivers) = camera(consumers, |_| {});
    inner.lock().request.when_gone = WhenGone::NotFound;
    (camera, inner, receivers)
}

#[test]
fn when_gone_not_found_reports_not_found_on_a_user_reopen() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera_not_found(1);
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
}

/// A user's request that joins a device's pass adds no lookup as the
/// user's: one pass, one call, and the joined block finds the cause
/// cleared by the pass that acted.
#[test]
fn when_gone_not_found_ignores_a_user_cause_merged_into_another_pass() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera_not_found(1);
    let passes = pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(passes.load(Ordering::SeqCst), 1);
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
}

/// The find is asked once, for the camera's own id, as a device's, and its
/// answer is what the pass reports: the policy is no short cut past the
/// find. A real camera returning is checked by hand.
#[test]
fn when_gone_not_found_still_reopens_the_same_camera_on_a_user_reopen() {
    let _flag = recorder();
    let busy = StageError::capture(CaptureErrorKind::Busy);
    lookup().first_answer = Some(busy);
    let (camera, inner, mut receivers) = camera_not_found(1);
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(busy));
}

/// The policy changes the cause the find is asked with, not whether the
/// user's pass acts.
#[test]
fn when_gone_not_found_a_user_request_still_acts_during_an_interruption() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera_not_found(1);
    post_interrupted(&session_of(&inner));
    assert!(inner.shared.interrupted());
    reopener(&camera)(ReopenCause::User);
    flush(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
}

/// A device's pass: the find is asked once, for the camera's own id, as a
/// device's, and its answer is what the pass reports. A real camera
/// returning is checked by hand.
#[test]
fn when_gone_not_found_a_device_arrival_reopens_the_chosen_camera_when_it_returns() {
    let _flag = recorder();
    let busy = StageError::capture(CaptureErrorKind::Busy);
    lookup().first_answer = Some(busy);
    let (camera, inner, mut receivers) = camera_not_found(1);
    reopener(&camera)(ReopenCause::Device);
    flush(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(receivers[0].next_frame(Duration::ZERO).err(), Some(busy));
}

/// A user's request made inside a device pass's lookup adds no lookup.
#[test]
fn when_gone_not_found_ignores_a_user_request_made_during_the_lookup() {
    let _flag = recorder();
    let (camera, inner, mut receivers) = camera_not_found(1);
    probe_asking_user(&camera, false);
    reopener(&camera)(ReopenCause::Device);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Device]));
    assert_eq!(
        receivers[0].next_frame(Duration::ZERO).err(),
        Some(not_found())
    );
}

/// A user's request that joins a permission pass adds no lookup.
#[test]
fn when_gone_not_found_ignores_a_user_cause_merged_into_a_permission_pass() {
    let _flag = recorder();
    let (camera, inner, _receivers) = camera_not_found(1);
    let passes = pause_asking(&camera, Some(ReopenCause::User));
    reopener(&camera)(ReopenCause::Permission);
    flush_twice(&inner);
    assert_eq!(calls(), looked_up(&[ReopenCause::Permission]));
    assert_eq!(passes.load(Ordering::SeqCst), 1);
}

// --- the camera system of a capture child ------------------------------------------

/// A child never reopens a camera of its own (the host's policy decides,
/// ADR-0032), so its system gives no handle, where `AvFoundation` gives
/// one that rebuilds sessions.
#[test]
fn the_child_systems_cameras_have_no_reopener() {
    let _flag = recorder();
    let (camera, _inner, _receivers) = camera(1, |_| {});
    let child = ChildAvFoundation {
        report: Arc::new(|_: ChildState| ()),
    };
    assert!(child.reopener(&camera).is_none());
    assert!(AvFoundation.reopener(&camera).is_some());
}
