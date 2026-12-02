// SPDX-License-Identifier: GPL-3.0-or-later
//! The reopen (ADR-0013) against the scripted calls: whether a request
//! acts, which camera is opened, the camera's drop racing a reopen, and
//! the fact that a reopen is under way. Names follow the macOS backend's
//! (`macos/tests/reopen.rs`) where the behaviour is the same. No test opens
//! a device or sleeps: every wait is for something in the call log, bounded
//! only to fail rather than hang. Every test that opens takes
//! [`one_at_a_time`].

use std::sync::Arc;

use garim_core::CaptureGeneration;

use super::*;
use crate::capture::ReopenCause::{Permission, User};

/// A scratch device root holding empty `video<N>` entries, for the
/// listing a user's reopen makes; removed when dropped.
struct Root(PathBuf);

impl Root {
    fn new(test: &str, numbers: &[u32]) -> Root {
        let name = format!("garim-reopen-{}-{test}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let root = Root(dir);
        for &number in numbers {
            std::fs::write(root.node(number), b"").unwrap();
        }
        root
    }

    fn node(&self, number: u32) -> PathBuf {
        self.0.join(format!("video{number}"))
    }

    fn unplug(&self, number: u32) {
        std::fs::remove_file(self.node(number)).unwrap();
    }
}

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Releases every hold of the script when dropped, so a test that fails
/// while a call is held does not leave a capture thread (and the
/// one-camera guard) behind for the tests after it.
struct Held(Scripted);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.release();
    }
}

fn holding(calls: &Scripted, kind: &Answer) -> Held {
    calls.hold(kind);
    Held(calls.clone())
}

fn holding_wake(calls: &Scripted) -> Held {
    calls.hold_wake();
    Held(calls.clone())
}

fn until_woken() -> Answer {
    Answer::Poll(PollAnswer::UntilWoken)
}

/// Blocking polls at the end of a script, for parks and runs the test
/// does not count.
fn spare_polls(calls: &Scripted) {
    for _ in 0..4 {
        calls.push(until_woken());
    }
}

fn begin_with(calls: &Scripted, root: &Root, request: CaptureRequest, bounds: Bounds) -> Opening {
    start(calls.clone(), root.node(0), root.0.clone(), request, bounds).unwrap()
}

/// Opens `root`'s `video0` with one receiver.
fn begin(calls: &Scripted, root: &Root) -> Opening {
    begin_with(calls, root, request(), TESTING)
}

fn two_consumers() -> CaptureRequest {
    CaptureRequest {
        consumers: NonZeroU8::new(2).unwrap(),
        ..request()
    }
}

/// A request for a camera the user chose: a reopen opens no other one.
fn request_not_found() -> CaptureRequest {
    CaptureRequest {
        when_gone: WhenGone::NotFound,
        ..request()
    }
}

fn ask(running: &Running<Scripted>, cause: ReopenCause) {
    (running.reopener().ask)(cause);
}

fn under_way(running: &Running<Scripted>) -> bool {
    (running.reopener().reopening)()
}

fn count(calls: &Scripted, which: impl Fn(&Call) -> bool) -> usize {
    calls.log().iter().filter(|call| which(call)).count()
}

fn opens(calls: &Scripted) -> usize {
    count(calls, |call| matches!(call, Call::Open(_)))
}

fn set_formats(calls: &Scripted) -> usize {
    count(calls, |call| matches!(call, Call::SetFormat { .. }))
}

fn streams(calls: &Scripted) -> usize {
    count(calls, |call| matches!(call, Call::StreamOn { .. }))
}

fn buffer_requests(calls: &Scripted) -> usize {
    count(calls, |call| {
        matches!(call, Call::RequestBuffers { count: 4, .. })
    })
}

/// Waits until `which` has been called `n` times.
fn wait_calls(calls: &Scripted, n: usize, which: impl Fn(&Call) -> bool) {
    let done = |log: &[Call]| log.iter().filter(|call| which(call)).count() >= n;
    assert!(calls.wait_for(WAIT, done), "{:?}", calls.log());
}

fn wait_polls(calls: &Scripted, n: usize) {
    wait_calls(calls, n, |call| matches!(call, Call::Poll { .. }));
}

fn wait_parks(calls: &Scripted, n: usize) {
    wait_calls(calls, n, |call| {
        matches!(call, Call::Poll { device: Fd(-1), .. })
    });
}

/// Waits until the thread has drained the wake pipe `drains` times and
/// polled again after that: what the wake asked for is done.
fn wait_settled(calls: &Scripted, drains: usize) {
    let settled = |log: &[Call]| {
        let mut seen = 0;
        log.iter().any(|call| {
            if matches!(call, Call::Drain(_)) {
                seen += 1;
            }
            seen >= drains && matches!(call, Call::Poll { .. })
        })
    };
    assert!(calls.wait_for(WAIT, settled), "{:?}", calls.log());
}

/// Waits until the camera's drop has closed the wake pipe's write end.
fn wait_closing(calls: &Scripted) {
    wait_calls(calls, 1, |call| *call == Call::CloseWake(WAKE_WRITE));
}

/// The next frame, past the errors that came before it.
fn next_picture(receiver: &mut FrameReceiver) -> PooledFrame {
    for _ in 0..3 {
        if let Ok(frame) = receiver.next_frame(WAIT) {
            return frame;
        }
    }
    panic!("no frame arrived");
}

fn generation_of(frame: &PooledFrame) -> CaptureGeneration {
    frame.stamp().generation()
}

fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

/// A camera at `video0` waiting in its stream, with a whole reopen
/// scripted after it.
fn idle_camera(test: &str) -> (Scripted, Root, Opening) {
    let root = Root::new(test, &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    spare_polls(&calls);
    let opening = begin(&calls, &root);
    wait_polls(&calls, 1);
    (calls, root, opening)
}

/// A camera at `video0` that has handed over one frame (not yet taken)
/// and waits in its stream, with a whole reopen scripted after it.
fn delivering_camera(test: &str) -> (Scripted, Root, Opening) {
    let root = Root::new(test, &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    push_frame(&calls, 1, FRAME, 0);
    calls.push(until_woken());
    script.push_again(&calls);
    spare_polls(&calls);
    let opening = begin(&calls, &root);
    wait_polls(&calls, 2);
    (calls, root, opening)
}

/// The camera's own stream ends as an unplug does: `poll` reports an
/// error, `DQBUF` `ENODEV`.
fn push_unplug(calls: &Scripted) {
    calls.push(Answer::Poll(PollAnswer::Now(Ok(Ready {
        device_error: true,
        ..Ready::default()
    }))));
    calls.push(Answer::DequeueBuffer(Err(errno(libc::ENODEV))));
}

fn camera_with_bus(bus_info: &'static str) -> Script {
    Script {
        bus_info,
        ..Script::yuyv()
    }
}

// --- the rule and the fact -----------------------------------------------------

#[test]
fn reopen_acts_follows_its_table() {
    let (publisher, _receivers) = hand_off(size(), NonZeroU8::MIN, None).unwrap();
    let shared = Shared::new(&publisher, None);
    let warm_up = u64::try_from(WARM_UP.as_millis()).unwrap();
    assert!(shared.acts(at(0)), "running and silent");
    shared.published.store(1, SeqCst);
    assert!(!shared.acts(at(0)), "delivering");
    shared.mark.store(1, SeqCst);
    assert!(shared.acts(at(0)), "silent since the last mark");
    *lock(&shared.acted) = Some(Acted {
        published: 1,
        failed: 0,
        began: at(0),
    });
    assert!(!shared.acts(at(0)), "warming up");
    assert!(shared.acts(at(warm_up)), "the warm-up passed");
    shared.failed.store(1, SeqCst);
    assert!(shared.acts(at(0)), "warming up, the stream ended");
    shared.closing.store(true, SeqCst);
    assert!(!shared.acts(at(0)), "closing");
}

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
    assert!(reopening(true, None, 0, 0, at(1_000_000)));
    assert!(reopening(true, acted(1, 1, 0), 9, 9, at(1_000_000)));
    assert!(!reopening(false, None, 0, 0, at(0)));
    assert!(reopening(false, acted(3, 2, 100), 3, 2, at(100)));
    assert!(reopening(false, acted(3, 2, 100), 3, 2, at(99 + warm_up)));
    assert!(!reopening(false, acted(3, 2, 100), 4, 2, at(101)));
    assert!(!reopening(false, acted(3, 2, 100), 3, 3, at(101)));
    assert!(!reopening(false, acted(3, 2, 100), 3, 2, at(100 + warm_up)));
}

/// A count loaded before the capture thread's `fail` raised the mark
/// must not lower it again.
#[test]
fn the_hook_never_lowers_the_mark() {
    let (publisher, _receivers) = hand_off(size(), NonZeroU8::MIN, None).unwrap();
    let shared = Shared::new(&publisher, None);
    shared.published.store(5, SeqCst);
    shared.mark.store(9, SeqCst);
    assert_eq!(shared.on_timeout(), None);
    assert_eq!(shared.mark.load(SeqCst), 9);
}

#[test]
fn the_hook_raises_the_mark_to_the_count() {
    let (publisher, _receivers) = hand_off(size(), NonZeroU8::MIN, None).unwrap();
    let shared = Shared::new(&publisher, None);
    shared.published.store(9, SeqCst);
    shared.mark.store(5, SeqCst);
    assert_eq!(shared.on_timeout(), None);
    assert_eq!(shared.mark.load(SeqCst), 9);
}

#[test]
fn the_strongest_cause_wins_the_merge() {
    assert!(rank(User) > rank(ReopenCause::Device));
    assert!(rank(ReopenCause::Device) > rank(Permission));
    assert!(rank(Permission) > 0);
}

// --- whether a request acts ----------------------------------------------------

#[test]
fn a_request_after_a_frame_then_a_receiver_timeout_acts() {
    let _one = one_at_a_time();
    let (calls, _root, (running, mut receivers)) = delivering_camera("after-a-timeout");
    assert!(receivers[0].next_frame(Duration::ZERO).is_ok());
    let silence = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&silence), Some(CaptureErrorKind::Timeout));
    ask(&running, User);
    wait_settled(&calls, 1);
    assert_eq!(opens(&calls), 2);
}

#[test]
fn a_request_while_frames_arrive_does_nothing() {
    let _one = one_at_a_time();
    let (calls, _root, (running, mut receivers)) = delivering_camera("while-delivering");
    ask(&running, User);
    wait_settled(&calls, 1);
    assert_eq!(opens(&calls), 1);
    assert_eq!(
        count(&calls, |call| matches!(call, Call::StreamOff { .. })),
        0
    );
    assert!(receivers[0].next_frame(Duration::ZERO).is_ok());
}

#[test]
fn a_wake_with_no_flag_is_ignored() {
    let _one = one_at_a_time();
    let (calls, _root, (_running, _receivers)) = idle_camera("empty-wake");
    calls.wake(&WakeWrite(WAKE_WRITE)).unwrap();
    wait_settled(&calls, 1);
    assert_eq!(opens(&calls), 1);
    assert_eq!(
        count(&calls, |call| matches!(call, Call::StreamOff { .. })),
        0
    );
}

/// A reopened stream counts its idle turns from zero: the old stream's
/// turns, one short of the limit, do not end the new one.
#[test]
fn a_reopen_starts_a_fresh_idle_count() {
    let _one = one_at_a_time();
    let root = Root::new("fresh-idle", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    let eagain = || Answer::Poll(PollAnswer::Now(Err(errno(libc::EAGAIN))));
    let short = MAX_IDLE_TURNS - 1;
    for _ in 0..short {
        calls.push(eagain());
    }
    calls.push(until_woken());
    script.push_again(&calls);
    for _ in 0..short {
        calls.push(eagain());
    }
    push_frame(&calls, 1, FRAME, 0);
    spare_polls(&calls);
    let (running, mut receivers) = begin(&calls, &root);
    wait_polls(&calls, short as usize + 1);
    ask(&running, User);
    let mut kinds = Vec::new();
    let arrived = (0..3).any(|_| match receivers[0].next_frame(WAIT) {
        Ok(_) => true,
        Err(error) => {
            kinds.push(kind_of(&Err(error)));
            false
        }
    });
    assert!(arrived, "no frame after the reopen: {kinds:?}");
    assert!(!kinds.contains(&Some(CaptureErrorKind::Other)), "{kinds:?}");
}

#[test]
fn empty_wakes_do_not_reset_the_idle_limit() {
    let _one = one_at_a_time();
    let root = Root::new("idle-limit", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    let half = MAX_IDLE_TURNS / 2;
    let eagain = || Answer::Poll(PollAnswer::Now(Err(errno(libc::EAGAIN))));
    for _ in 0..half {
        calls.push(eagain());
    }
    calls.push(until_woken());
    for _ in 0..half {
        calls.push(eagain());
    }
    spare_polls(&calls);
    let (_running, mut receivers) = begin(&calls, &root);
    wait_polls(&calls, half as usize + 1);
    calls.wake(&WakeWrite(WAKE_WRITE)).unwrap();
    let ended = receivers[0].next_frame(WAIT);
    assert_eq!(kind_of(&ended), Some(CaptureErrorKind::Other));
}

#[test]
fn requests_while_one_is_queued_count_as_one() {
    let _one = one_at_a_time();
    let root = Root::new("queued", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    spare_polls(&calls);
    // The thread is held in its first wait, so every request is queued.
    let _held = holding(&calls, &until_woken());
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    for _ in 0..3 {
        ask(&running, ReopenCause::Device);
    }
    calls.release();
    wait_settled(&calls, 1);
    assert_eq!(opens(&calls), 2);
    drop(running);
    assert_eq!(opens(&calls), 2);
}

#[test]
fn the_strongest_cause_of_merged_requests_is_used() {
    let _one = one_at_a_time();
    // Only the user's request opens `video1` once `video0` is gone.
    let root = Root::new("strongest", &[0, 1]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    calls.push(Answer::Open(Ok(())));
    calls.push(Answer::QueryCapability(Ok(script.capability())));
    script.push_again(&calls);
    spare_polls(&calls);
    let _held = holding(&calls, &until_woken());
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    root.unplug(0);
    ask(&running, Permission);
    ask(&running, User);
    ask(&running, ReopenCause::Device);
    calls.release();
    wait_settled(&calls, 1);
    assert!(calls.log().contains(&Call::Open(root.node(1))));
    assert_eq!(streams(&calls), 2);
}

/// The call is made on another thread, so a handle that blocked fails the
/// test after five seconds instead of hanging it.
#[test]
fn a_reopen_never_blocks_its_caller() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("never-blocks");
    let _held = holding(&calls, &Answer::Open(Ok(())));
    let asked = running.reopener().ask;
    returns_in_time(move || {
        asked(User);
        asked(User);
    });
    calls.release();
    wait_settled(&calls, 1);
    assert_eq!(opens(&calls), 2);
}

#[test]
fn a_request_during_a_reopens_open_counts_as_that_one() {
    let _one = one_at_a_time();
    let root = Root::new("during-open", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    calls.push(Answer::Open(Err(errno(libc::EBUSY))));
    spare_polls(&calls);
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    let _held = holding(&calls, &Answer::Open(Ok(())));
    ask(&running, User);
    wait_calls(&calls, 2, |call| matches!(call, Call::Open(_)));
    ask(&running, User);
    ask(&running, ReopenCause::Device);
    calls.release();
    // The failed pass parks; the two later bytes make one empty wake.
    wait_settled(&calls, 2);
    assert_eq!(opens(&calls), 2);
}

#[test]
fn a_request_during_a_warm_up_does_nothing() {
    let _one = one_at_a_time();
    let root = Root::new("warm-up", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    // The reopened stream's first wait, and one more per request.
    for _ in 0..4 {
        calls.push(until_woken());
    }
    script.push_again(&calls);
    spare_polls(&calls);
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_settled(&calls, 1);
    for (cause, drains) in [Permission, ReopenCause::Device, User].into_iter().zip(2..) {
        ask(&running, cause);
        wait_settled(&calls, drains);
    }
    assert_eq!(opens(&calls), 2, "a request tore a starting stream down");
    calls.advance(WARM_UP);
    ask(&running, User);
    wait_settled(&calls, 5);
    assert_eq!(opens(&calls), 3);
}

#[test]
fn a_request_after_the_stream_ended_acts_during_a_warm_up() {
    let _one = one_at_a_time();
    let root = Root::new("ended-in-warm-up", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    push_unplug(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    spare_polls(&calls);
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_parks(&calls, 1);
    ask(&running, ReopenCause::Device);
    wait_settled(&calls, 2);
    assert_eq!(opens(&calls), 3);
}

// --- which camera ----------------------------------------------------------------

#[test]
fn an_unplugged_camera_is_opened_again_at_its_path() {
    let _one = one_at_a_time();
    let root = Root::new("replugged", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    push_unplug(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    push_frame(&calls, 1, FRAME, 0);
    spare_polls(&calls);
    let (running, mut receivers) = begin(&calls, &root);
    let unplugged = receivers[0].next_frame(WAIT);
    assert_eq!(kind_of(&unplugged), Some(CaptureErrorKind::NotFound));
    wait_parks(&calls, 1);
    ask(&running, ReopenCause::Device);
    let _ = next_picture(&mut receivers[0]);
    let at_path = count(&calls, |call| *call == Call::Open(root.node(0)));
    assert_eq!((opens(&calls), at_path), (2, 2));
}

/// A camera whose `video0` answers with `other`'s identity at the
/// reopen, which is asked for `cause`.
fn another_at_the_path(test: &str, cause: ReopenCause) -> (Scripted, Opening) {
    let root = Root::new(test, &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    camera_with_bus("usb-0000:00:14.0-2").push_camera(&calls);
    spare_polls(&calls);
    let (running, receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, cause);
    wait_settled(&calls, 1);
    (calls, (running, receivers))
}

#[test]
fn another_camera_at_the_old_path_is_not_configured() {
    let _one = one_at_a_time();
    let (calls, _opening) = another_at_the_path("not-configured", ReopenCause::Device);
    assert_eq!(set_formats(&calls), 1);
}

#[test]
fn another_camera_at_the_old_path_is_not_opened_for_a_device_cause() {
    let _one = one_at_a_time();
    let (calls, (_running, mut receivers)) =
        another_at_the_path("not-for-a-device", ReopenCause::Device);
    let not_found = Some(CaptureErrorKind::NotFound);
    assert_eq!(kind_of(&receivers[0].next_frame(Duration::ZERO)), not_found);
    let later = receivers[0].next_frame(Duration::from_millis(10));
    assert_eq!(kind_of(&later), not_found);
    // No listing for another camera: only the first open and the check.
    assert_eq!((opens(&calls), streams(&calls)), (2, 1));
}

#[test]
fn the_same_names_with_another_index_are_another_camera() {
    let _one = one_at_a_time();
    let root = Root::new("another-index", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_camera(&calls);
    spare_polls(&calls);
    calls.index(&root.node(0), 0);
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    calls.index(&root.node(0), 2);
    ask(&running, ReopenCause::Device);
    wait_settled(&calls, 1);
    assert_eq!((opens(&calls), set_formats(&calls)), (2, 1));
}

#[test]
fn a_users_request_opens_the_default_camera_when_another_answers_at_its_path() {
    let _one = one_at_a_time();
    let root = Root::new("default-at-path", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    let other = camera_with_bus("usb-0000:00:14.0-2");
    other.push_camera(&calls);
    calls.push(Answer::Open(Ok(())));
    calls.push(Answer::QueryCapability(Ok(other.capability())));
    other.push_again(&calls);
    spare_polls(&calls);
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_settled(&calls, 1);
    // The first open, the check, the listing, the open of what it found.
    assert_eq!(opens(&calls), 4);
    assert_eq!((set_formats(&calls), streams(&calls)), (2, 2));
}

#[test]
fn a_users_request_opens_the_default_camera_when_its_own_is_gone() {
    let _one = one_at_a_time();
    let root = Root::new("default-gone", &[0, 1]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    push_unplug(&calls);
    calls.push(until_woken());
    let other = camera_with_bus("usb-0000:00:14.0-2");
    calls.push(Answer::Open(Ok(())));
    calls.push(Answer::QueryCapability(Ok(other.capability())));
    other.push_again(&calls);
    push_unplug(&calls);
    calls.push(until_woken());
    other.push_again(&calls);
    spare_polls(&calls);
    let (running, _receivers) = begin(&calls, &root);
    wait_parks(&calls, 1);
    root.unplug(0);
    ask(&running, User);
    wait_parks(&calls, 2);
    // A device's request now finds the camera it opened, at its node.
    ask(&running, ReopenCause::Device);
    wait_settled(&calls, 2);
    let at_new = count(&calls, |call| *call == Call::Open(root.node(1)));
    assert_eq!((at_new, set_formats(&calls)), (3, 3));
}

/// Access refused at the recorded node is its own error: even a user's
/// request does not open another camera for it.
#[test]
fn a_users_reopen_refused_access_does_not_fall_back() {
    let _one = one_at_a_time();
    let root = Root::new("refused-access", &[0, 1]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    calls.push(Answer::Open(Err(errno(libc::EACCES))));
    spare_polls(&calls);
    let (running, mut receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_settled(&calls, 1);
    let refused = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&refused), Some(CaptureErrorKind::Permission));
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(1))), 0);
}

#[test]
fn garims_own_camera_is_never_the_one_reopened() {
    let _one = one_at_a_time();
    let root = Root::new("never-garims", &[0, 1]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    spare_polls(&calls);
    calls.name(&root.node(1), "Garim Camera\n");
    let (running, mut receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    root.unplug(0);
    ask(&running, User);
    wait_settled(&calls, 1);
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(1))), 0);
    let next = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::NotFound));
}

// --- a camera the user chose (`WhenGone::NotFound`) -------------------------------

/// The other camera's answers at `video1`, as a fall-back would take them:
/// the listing's open, then a whole open and stream.
fn push_another_camera(calls: &Scripted) {
    let other = camera_with_bus("usb-0000:00:14.0-2");
    calls.push(Answer::Open(Ok(())));
    calls.push(Answer::QueryCapability(Ok(other.capability())));
    other.push_again(calls);
}

/// Opens `video0` under `WhenGone::NotFound` with a camera at `video1`,
/// unplugs `video0`, asks `causes` as one merged request and checks that
/// the reopen reported `NotFound` and opened nothing at `video1`.
fn reports_not_found_when_gone(test: &str, causes: &[ReopenCause]) {
    let root = Root::new(test, &[0, 1]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    push_another_camera(&calls);
    spare_polls(&calls);
    let held = holding(&calls, &until_woken());
    let (running, mut receivers) = begin_with(&calls, &root, request_not_found(), TESTING);
    wait_polls(&calls, 1);
    root.unplug(0);
    for &cause in causes {
        ask(&running, cause);
    }
    drop(held);
    wait_settled(&calls, 1);
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(1))), 0);
    assert_eq!(streams(&calls), 1);
    let next = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::NotFound));
}

#[test]
fn when_gone_not_found_reports_not_found_on_a_user_reopen() {
    let _one = one_at_a_time();
    reports_not_found_when_gone("chosen-gone", &[User]);
    // On Linux causes merge before the wake: a user's request merged into
    // a pass asked for others is the same pass.
    reports_not_found_when_gone(
        "chosen-gone-merged",
        &[Permission, User, ReopenCause::Device],
    );
}

#[test]
fn when_gone_not_found_reports_not_found_when_another_camera_answers_at_its_path() {
    let _one = one_at_a_time();
    let root = Root::new("chosen-at-path", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    camera_with_bus("usb-0000:00:14.0-2").push_camera(&calls);
    push_another_camera(&calls);
    spare_polls(&calls);
    let (running, mut receivers) = begin_with(&calls, &root, request_not_found(), TESTING);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_settled(&calls, 1);
    // The first open and the check; no listing, no open of what it found.
    let counted = (opens(&calls), set_formats(&calls), streams(&calls));
    assert_eq!(counted, (2, 1, 1));
    let next = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&next), Some(CaptureErrorKind::NotFound));
}

#[test]
fn when_gone_not_found_still_reopens_the_same_camera_on_a_user_reopen() {
    let _one = one_at_a_time();
    let root = Root::new("chosen-present", &[0, 1]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    push_frame(&calls, 1, FRAME, 0);
    // After `video0`'s answers, so its reopen takes its own.
    push_another_camera(&calls);
    spare_polls(&calls);
    let (running, mut receivers) = begin_with(&calls, &root, request_not_found(), TESTING);
    wait_polls(&calls, 1);
    ask(&running, User);
    let _ = next_picture(&mut receivers[0]);
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(0))), 2);
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(1))), 0);
    assert_eq!(streams(&calls), 2);
}

/// A refused user's reopen leaves the recorded node and identity as they
/// were, so a device's request finds the chosen camera when it returns.
#[test]
fn when_gone_not_found_a_device_request_reopens_the_chosen_camera_when_it_returns() {
    let _one = one_at_a_time();
    let root = Root::new("chosen-returns", &[0, 1]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    push_unplug(&calls);
    calls.push(until_woken());
    calls.push(until_woken());
    script.push_again(&calls);
    push_frame(&calls, 1, FRAME, 0);
    // After `video0`'s answers, so its reopen takes its own.
    push_another_camera(&calls);
    spare_polls(&calls);
    let (running, mut receivers) = begin_with(&calls, &root, request_not_found(), TESTING);
    wait_parks(&calls, 1);
    root.unplug(0);
    ask(&running, User);
    wait_parks(&calls, 2);
    std::fs::write(root.node(0), b"").unwrap();
    ask(&running, ReopenCause::Device);
    let _ = next_picture(&mut receivers[0]);
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(0))), 2);
    assert_eq!(count(&calls, |call| *call == Call::Open(root.node(1))), 0);
    assert_eq!(streams(&calls), 2);
}

#[test]
fn a_failed_reopen_parks_and_a_later_request_tries_again() {
    let _one = one_at_a_time();
    let root = Root::new("tries-again", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    calls.push(Answer::Open(Err(errno(libc::EBUSY))));
    calls.push(until_woken());
    script.push_again(&calls);
    push_frame(&calls, 1, FRAME, 0);
    spare_polls(&calls);
    let (running, mut receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_parks(&calls, 1);
    let busy = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&busy), Some(CaptureErrorKind::Busy));
    ask(&running, User);
    let _ = next_picture(&mut receivers[0]);
    assert_eq!(opens(&calls), 3);
}

#[test]
fn the_diagnostics_follow_the_reopened_format() {
    let _one = one_at_a_time();
    let root = Root::new("diagnostics", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    push_frame(&calls, 1, FRAME, 0);
    calls.push(until_woken());
    let slower = Script {
        rate: Fract {
            numerator: 1,
            denominator: 25,
        },
        ..Script::yuyv()
    };
    slower.push_again(&calls);
    spare_polls(&calls);
    let (running, mut receivers) = begin(&calls, &root);
    assert!(receivers[0].next_frame(WAIT).is_ok());
    wait_polls(&calls, 2);
    assert_eq!(running.diagnostics().last_buffer_code, Some(*b"YUYV"));
    let _ = receivers[0].next_frame(Duration::ZERO);
    ask(&running, User);
    wait_settled(&calls, 1);
    let diagnostics = running.diagnostics();
    assert_eq!(diagnostics.active.max_fps, 25.0);
    assert_eq!(diagnostics.last_buffer_code, None);
    assert_eq!(diagnostics.last_matrix, None);
}

// --- the close -------------------------------------------------------------------

#[test]
fn a_reopen_after_the_camera_dropped_opens_nothing() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("after-the-drop");
    let reopener = running.reopener();
    // Held, so the handle reaches the state and must stop at `closing`.
    let shared = Arc::clone(&running.shared);
    drop(running);
    (reopener.ask)(User);
    assert!(!(reopener.reopening)());
    let log = calls.log();
    let closed = log
        .iter()
        .position(|call| *call == Call::CloseWake(WAKE_WRITE));
    let wakes_after = log[closed.unwrap()..]
        .iter()
        .filter(|c| matches!(c, Call::Wake(_)));
    assert_eq!((wakes_after.count(), opens(&calls)), (0, 1));
    drop(shared);
    (reopener.ask)(User);
}

/// A request held inside its write while the camera drops on another
/// thread. Not flaky: the only timing is a bounded wait (100 ms) for
/// something a correct drop never does, close the write end while the
/// request writes; a slow machine can only make that wait pass.
#[test]
fn a_request_racing_the_drop_writes_to_no_closed_descriptor() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("racing-the-drop");
    let _held = holding_wake(&calls);
    let asked = running.reopener().ask;
    let asking = std::thread::spawn(move || asked(User));
    wait_calls(&calls, 1, |call| *call == Call::Wake(WAKE_WRITE));
    let dropping = std::thread::spawn(move || drop(running));
    let closed_early = calls.wait_for(Duration::from_millis(100), |log| {
        log.contains(&Call::CloseWake(WAKE_WRITE))
    });
    calls.release();
    let asked = asking.join();
    dropping.join().unwrap();
    assert!(!closed_early, "the write end closed while a request wrote");
    assert!(asked.is_ok(), "the request wrote to a closed descriptor");
}

/// Holds the reopen's open at the call `held` names, drops the camera on
/// another thread, and releases the open once the drop has begun.
fn drop_during_a_reopen(test: &str, held: &Answer, reached: impl Fn(&Call) -> bool) -> Scripted {
    let (calls, _root, (running, _receivers)) = idle_camera(test);
    let _held = holding(&calls, held);
    ask(&running, User);
    wait_calls(&calls, 2, reached);
    let dropping = std::thread::spawn(move || drop(running));
    wait_closing(&calls);
    calls.release();
    dropping.join().unwrap();
    calls
}

#[test]
fn a_drop_during_a_reopens_query_configures_nothing() {
    let _one = one_at_a_time();
    let reached = |call: &Call| matches!(call, Call::QueryCapability(_));
    let held = Answer::QueryCapability(Ok(Capability::zeroed()));
    let calls = drop_during_a_reopen("drop-in-query", &held, reached);
    assert_eq!((set_formats(&calls), streams(&calls)), (1, 1));
}

#[test]
fn a_drop_during_a_reopens_open_never_streams() {
    let _one = one_at_a_time();
    let reached = |call: &Call| matches!(call, Call::SetFormat { .. });
    let held = Answer::SetFormat(Ok(Format::zeroed()));
    let calls = drop_during_a_reopen("drop-in-format", &held, reached);
    assert_eq!((buffer_requests(&calls), streams(&calls)), (1, 1));
}

#[test]
fn a_drop_during_a_reopens_buffer_mapping_never_streams() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("drop-in-buffers");
    // Held at the reopen's open first, so the old device's `REQBUFS(0)`
    // passes; then at its `REQBUFS(4)`.
    let _held = holding(&calls, &Answer::Open(Ok(())));
    ask(&running, User);
    wait_calls(&calls, 2, |call| matches!(call, Call::Open(_)));
    let _held = holding(
        &calls,
        &Answer::RequestBuffers(Ok(RequestBuffers::zeroed())),
    );
    wait_calls(&calls, 2, |call| {
        matches!(call, Call::RequestBuffers { count: 4, .. })
    });
    let dropping = std::thread::spawn(move || drop(running));
    wait_closing(&calls);
    calls.release();
    dropping.join().unwrap();
    assert_eq!(streams(&calls), 1);
}

#[test]
fn a_reopen_in_flight_when_the_camera_drops_ends_closed() {
    let _one = one_at_a_time();
    let (calls, _root, (running, mut receivers)) = idle_camera("in-flight");
    // Held in the old device's teardown, before the pass looks at `closing`.
    let _held = holding(&calls, &Answer::StreamOff(Ok(())));
    ask(&running, User);
    wait_calls(&calls, 1, |call| matches!(call, Call::StreamOff { .. }));
    let dropping = std::thread::spawn(move || drop(running));
    wait_closing(&calls);
    calls.release();
    dropping.join().unwrap();
    assert_eq!(opens(&calls), 1, "the reopen opened after the drop began");
    for _ in 0..2 {
        let closed = receivers[0].next_frame(Duration::ZERO);
        assert_eq!(kind_of(&closed), Some(CaptureErrorKind::Other));
    }
}

#[test]
fn a_panicking_reopen_still_closes_on_drop() {
    let _one = one_at_a_time();
    let root = Root::new("panicking", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    // No answer for the reopen's open: the scripted call panics there.
    spare_polls(&calls);
    let (running, mut receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_settled(&calls, 1);
    let failed = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&failed), Some(CaptureErrorKind::Other));
    assert!(!under_way(&running));
    // The panicking pass ended: a later request runs again.
    calls.push(Answer::Open(Err(errno(libc::EBUSY))));
    ask(&running, User);
    wait_settled(&calls, 2);
    assert_eq!(opens(&calls), 3);
    returns_in_time(move || drop(running));
    for _ in 0..2 {
        let closed = receivers[0].next_frame(Duration::ZERO);
        assert_eq!(kind_of(&closed), Some(CaptureErrorKind::Other));
    }
    assert!(OpenGuard::acquire().is_ok());
}

/// A stream ends on `EIO`, then the park's `poll` fails: the thread ends.
fn thread_gone(test: &str) -> (Scripted, Root, Opening) {
    let root = Root::new(test, &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(frame_ready());
    calls.push(Answer::DequeueBuffer(Err(errno(libc::EIO))));
    calls.push(Answer::Poll(PollAnswer::Now(Err(errno(libc::EINVAL)))));
    let opening = begin(&calls, &root);
    wait_until_free();
    (calls, root, opening)
}

#[test]
fn a_park_whose_poll_fails_ends_the_thread() {
    let _one = one_at_a_time();
    let (calls, _root, (running, mut receivers)) = thread_gone("park-fails");
    // The guard is free while the camera exists: the thread has ended,
    // its publisher with it.
    let closed = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&closed), Some(CaptureErrorKind::Other));
    assert!(calls.log().contains(&Call::CloseWake(WAKE_WRITE)));
    returns_in_time(move || drop(running));
}

#[test]
fn a_camera_whose_thread_is_gone_is_not_reopening() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = thread_gone("thread-gone");
    let wakes = count(&calls, |call| matches!(call, Call::Wake(_)));
    ask(&running, User);
    assert!(!under_way(&running));
    let after = count(&calls, |call| matches!(call, Call::Wake(_)));
    assert_eq!((after, opens(&calls)), (wakes, 1));
}

#[test]
fn the_receivers_close_before_the_devices_teardown() {
    let _one = one_at_a_time();
    let root = Root::new("receivers-first", &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    spare_polls(&calls);
    let (running, mut receivers) = begin_with(&calls, &root, request(), SHORT);
    wait_polls(&calls, 1);
    ask(&running, User);
    wait_settled(&calls, 1);
    // The reopened device's teardown hangs; every receiver is closed.
    let _held = holding(&calls, &Answer::StreamOff(Ok(())));
    returns_in_time(move || drop(running));
    let closed = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&closed), Some(CaptureErrorKind::Other));
    calls.release();
    wait_until_free();
}

// --- generations and the receivers -------------------------------------------------

/// A camera with `request`'s receivers that hands over one frame, then,
/// after a reopen, another.
fn frame_then_reopen(test: &str, request: CaptureRequest) -> (Scripted, Root, Opening) {
    let root = Root::new(test, &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    push_frame(&calls, 1, FRAME, 0);
    calls.push(until_woken());
    script.push_again(&calls);
    push_frame(&calls, 0, FRAME, 0);
    spare_polls(&calls);
    let opening = begin_with(&calls, &root, request, TESTING);
    wait_polls(&calls, 2);
    (calls, root, opening)
}

#[test]
fn the_first_frame_after_a_reopen_has_a_new_generation() {
    let _one = one_at_a_time();
    let (_calls, _root, (running, mut receivers)) = frame_then_reopen("generation", request());
    let before = generation_of(&receivers[0].next_frame(Duration::ZERO).unwrap());
    let _ = receivers[0].next_frame(Duration::ZERO);
    ask(&running, User);
    let after = generation_of(&next_picture(&mut receivers[0]));
    assert_ne!(before, after);
}

/// A frame of the old stream still waiting in a mailbox when the reopen
/// acts: the reset displaces it, so it never reaches the receiver after
/// the reset, and the new stream's frame is of a new generation.
#[test]
fn nothing_published_before_the_teardown_can_join_the_new_generation() {
    let _one = one_at_a_time();
    let (calls, _root, (running, mut receivers)) =
        frame_then_reopen("before-the-teardown", two_consumers());
    let old = generation_of(&receivers[1].next_frame(Duration::ZERO).unwrap());
    let _ = receivers[1].next_frame(Duration::ZERO);
    // The reopened stream's first wait is held, so nothing new arrives.
    let _held = holding(&calls, &until_woken());
    ask(&running, User);
    wait_polls(&calls, 3);
    let waiting = receivers[0].next_frame(Duration::ZERO);
    assert_eq!(kind_of(&waiting), Some(CaptureErrorKind::Timeout));
    calls.release();
    let new = generation_of(&next_picture(&mut receivers[0]));
    assert_ne!(old, new);
}

#[test]
fn the_publisher_outlives_a_reopen() {
    let _one = one_at_a_time();
    let (_calls, _root, (running, mut receivers)) = frame_then_reopen("outlives", two_consumers());
    for receiver in &mut receivers {
        assert!(receiver.next_frame(Duration::ZERO).is_ok());
    }
    let _ = receivers[0].next_frame(Duration::ZERO);
    ask(&running, User);
    for receiver in &mut receivers {
        let _ = next_picture(receiver);
    }
}

// --- the fact through the camera's getter ------------------------------------------

#[test]
fn a_request_reads_as_reopening_at_once() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("at-once");
    assert!(!under_way(&running));
    let _held = holding(&calls, &Answer::Open(Ok(())));
    ask(&running, User);
    assert!(under_way(&running), "asked, not yet run");
    calls.release();
    wait_settled(&calls, 1);
}

#[test]
fn the_getter_does_not_wait_for_a_running_reopen() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("getter");
    let _held = holding(&calls, &Answer::Open(Ok(())));
    ask(&running, User);
    wait_calls(&calls, 2, |call| matches!(call, Call::Open(_)));
    let reopening = running.reopener().reopening;
    let (answer, answered) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || answer.send(reopening()));
    let answered = answered.recv_timeout(WAIT);
    calls.release();
    reader.join().unwrap().unwrap();
    wait_settled(&calls, 1);
    assert_eq!(answered, Ok(true), "the getter waited for the reopen");
}

#[test]
fn a_reopen_that_fails_ends_the_fact() {
    let _one = one_at_a_time();
    let root = Root::new("fails", &[0]);
    let calls = Scripted::new();
    Script::yuyv().push(&calls);
    calls.push(until_woken());
    calls.push(Answer::Open(Err(errno(libc::EBUSY))));
    spare_polls(&calls);
    let (running, _receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    let _held = holding(&calls, &Answer::Open(Ok(())));
    ask(&running, User);
    wait_calls(&calls, 2, |call| matches!(call, Call::Open(_)));
    assert!(under_way(&running), "under way inside the open");
    calls.release();
    wait_settled(&calls, 1);
    assert!(!under_way(&running));
}

#[test]
fn a_request_that_is_not_needed_ends_the_fact() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = delivering_camera("not-needed");
    ask(&running, User);
    wait_settled(&calls, 1);
    assert_eq!(opens(&calls), 1);
    assert!(!under_way(&running));
}

/// A camera whose reopened stream's first wait is held, after a reopen
/// that acted; its stream then plays `then`.
fn reopened_and_held(test: &str, then: impl FnOnce(&Scripted)) -> (Scripted, Root, Opening) {
    let root = Root::new(test, &[0]);
    let calls = Scripted::new();
    let script = Script::yuyv();
    script.push(&calls);
    calls.push(until_woken());
    script.push_again(&calls);
    then(&calls);
    spare_polls(&calls);
    let (running, receivers) = begin(&calls, &root);
    wait_polls(&calls, 1);
    calls.hold(&until_woken());
    ask(&running, User);
    wait_polls(&calls, 2);
    (calls, root, (running, receivers))
}

#[test]
fn a_frame_after_a_reopen_clears_reopening() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) =
        reopened_and_held("frame-clears", |calls| push_frame(calls, 1, FRAME, 0));
    assert!(under_way(&running), "acted and not yet answered");
    calls.release();
    wait_polls(&calls, 3);
    assert!(!under_way(&running));
}

#[test]
fn a_skipped_frame_after_a_reopen_leaves_reopening_until_the_warm_up_ends() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = reopened_and_held("skipped", |calls| {
        push_frame(calls, 1, FRAME, BUF_FLAG_ERROR);
    });
    calls.release();
    wait_polls(&calls, 3);
    assert!(under_way(&running), "a skipped frame is no answer");
    calls.advance(WARM_UP);
    assert!(!under_way(&running));
}

#[test]
fn a_closed_camera_is_not_reopening() {
    let _one = one_at_a_time();
    let (calls, _root, (running, _receivers)) = idle_camera("closed");
    ask(&running, User);
    wait_settled(&calls, 1);
    let reopening = running.reopener().reopening;
    assert!(reopening(), "a reopen acted and is warming up");
    drop(running);
    assert!(!reopening());
}
