// SPDX-License-Identifier: GPL-3.0-or-later
//! The reopen: the fence between sessions, the run, the drop across it, the
//! device it opens, the rule and the fact. The owner-level tests run the
//! real owner thread with a scripted listing and a scripted session builder
//! (`scripted_seams`); the builder hands the test the owner's own numbered
//! callback object, and the test delivers through it. No device is
//! activated. Every wait is bounded and waits on an event, never a clock.

use std::thread::JoinHandle;
use std::time::Instant;

use super::super::owner::choosing_cause;
use super::super::reopen::{Acted, WARM_UP, cause_of, rank, reopen_acts, reopening};
use super::super::{MediaFoundation, OwnerStart, start_owner};
use super::*;
use crate::capture::{Capture, ReopenCause, Reopener, WhenGone};

/// How long any one wait of these tests may take.
const BOUND: Duration = Duration::from_secs(10);

/// The timeout hook's "ask the owner" in these tests: nothing, so every
/// listing check the owner serves was sent by the test.
fn ask_nothing(_: mpsc::SyncSender<Command>) -> Box<dyn Fn() + Send + Sync> {
    Box::new(|| {})
}

fn frame_request() -> CaptureRequest {
    CaptureRequest {
        output_size: size(WIDTH, HEIGHT),
        fps: NonZeroU32::new(30).unwrap(),
        consumers: NonZeroU8::MIN,
        when_gone: WhenGone::OpenDefault,
    }
}

fn interface(callback: Callback) -> IMFSourceReaderCallback {
    callback.into()
}

/// A trace that sends every step to the returned channel, then runs `also`
/// (which may block or panic).
fn watched(
    also: impl Fn(Step) + Send + Sync + 'static,
) -> (Trace, Arc<Seen>, mpsc::Receiver<Step>) {
    let (sent, steps) = mpsc::channel();
    let sent = Mutex::new(sent);
    let (trace, seen) = traced_with(move |step| {
        let _ = sent.lock().unwrap().send(step);
        also(step);
    });
    (trace, seen, steps)
}

/// A thread held at a stall point until released, or until this is dropped.
struct Held {
    entered: mpsc::Receiver<()>,
    go: mpsc::Sender<()>,
}

impl Held {
    fn reached(&self) {
        self.entered
            .recv_timeout(BOUND)
            .expect("the stall point was not reached");
    }

    fn release(&self) {
        let _ = self.go.send(());
    }
}

/// A trace hook that holds the thread noting the `nth` `step` (1-based),
/// and panics once released when `then_panic`.
fn hold(step: Step, nth: usize, then_panic: bool) -> (impl Fn(Step) + Send + Sync, Held) {
    let (reached, entered) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    let (reached, wait) = (Mutex::new(reached), Mutex::new(wait));
    let noted = AtomicUsize::new(0);
    let hook = move |at: Step| {
        if at == step && noted.fetch_add(1, SeqCst) + 1 == nth {
            let _ = reached.lock().unwrap().send(());
            let _ = wait.lock().unwrap().recv();
            assert!(!then_panic, "planted at {step:?}");
        }
    };
    (hook, Held { entered, go })
}

/// Holds the first callback of session `session` that reaches `at`.
fn hold_callback(shared: &Shared, at: Stall, session: u64) -> Held {
    let (reached, entered) = mpsc::channel();
    let (go, wait) = mpsc::channel();
    let (reached, wait) = (Mutex::new(reached), Mutex::new(wait));
    let once = AtomicBool::new(false);
    let planted = shared.stall.set(Box::new(move |point, number| {
        if point == at && number == session && !once.swap(true, SeqCst) {
            let _ = reached.lock().unwrap().send(());
            let _ = wait.lock().unwrap().recv();
        }
    }));
    assert!(planted.is_ok());
    Held { entered, go }
}

/// An open camera on the real owner thread with scripted seams; the
/// device's link is "A", listed alone at first.
struct Owned {
    camera: Option<MediaFoundationCamera>,
    receiver: FrameReceiver,
    reopener: Reopener,
    scripts: Scripts,
    seen: Arc<Seen>,
    steps: mpsc::Receiver<Step>,
    checks_sent: usize,
}

fn open_owned(
    scripts: Vec<Scripted>,
    also: impl Fn(Step) + Send + Sync + 'static,
    flush_bound: Duration,
    guard: bool,
) -> Owned {
    open_owned_with(scripts, also, flush_bound, guard, WhenGone::OpenDefault)
}

fn open_owned_with(
    scripts: Vec<Scripted>,
    also: impl Fn(Step) + Send + Sync + 'static,
    flush_bound: Duration,
    guard: bool,
    when_gone: WhenGone,
) -> Owned {
    let (trace, seen, steps) = watched(also);
    let (seams, scripts) = scripted_seams(scripts, &["A"], flush_bound);
    let start = OwnerStart {
        trace,
        seams,
        guard: guard.then(|| OpenGuard::acquire().unwrap()),
        ask: ask_nothing,
    };
    let device = DeviceId(String::from("A"));
    let request = CaptureRequest {
        when_gone,
        ..frame_request()
    };
    let (camera, mut receivers) =
        start_owner(ready(), &device, request, BOUND, start).expect("the scripted open failed");
    let reopener = MediaFoundation.reopener(&camera).unwrap();
    Owned {
        camera: Some(camera),
        receiver: receivers.pop().unwrap(),
        reopener,
        scripts,
        seen,
        steps,
        checks_sent: 0,
    }
}

fn plain(sessions: usize) -> Owned {
    open_owned(
        (0..sessions).map(|_| scripted()).collect(),
        |_| {},
        FLUSH_BOUND,
        false,
    )
}

fn plain_when_gone(sessions: usize, when_gone: WhenGone) -> Owned {
    open_owned_with(
        (0..sessions).map(|_| scripted()).collect(),
        |_| {},
        FLUSH_BOUND,
        false,
        when_gone,
    )
}

fn count(steps: &[Step], step: Step) -> usize {
    steps.iter().filter(|at| **at == step).count()
}

impl Owned {
    fn camera(&self) -> &MediaFoundationCamera {
        self.camera.as_ref().unwrap()
    }

    fn ask(&self, cause: ReopenCause) {
        (self.reopener.ask)(cause);
    }

    fn reopening(&self) -> bool {
        (self.reopener.reopening)()
    }

    fn reopen(&self) -> &Reopen {
        &self.camera().reopen
    }

    fn next(&mut self) -> Result<PooledFrame, StageError> {
        self.receiver.next_frame(Duration::ZERO)
    }

    fn builds(&self) -> usize {
        self.scripts.builds.load(SeqCst)
    }

    fn count(&self, step: Step) -> usize {
        count(&steps(&self.seen), step)
    }

    fn list(&self, ids: &[&str]) {
        let ids = ids.iter().map(|id| String::from(*id)).collect();
        *self.scripts.listing.lock().unwrap() = Ok(ids);
    }

    /// Holds the owner inside its next listing until released.
    fn pause_listing(&self) -> Held {
        let (reached, entered) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        *self.scripts.pause.lock().unwrap() = Some((reached, wait));
        Held { entered, go }
    }

    fn fail_listing(&self) {
        *self.scripts.listing.lock().unwrap() = Err(());
    }

    /// The next build's link and the owner's callback for its session.
    fn next_built(&self) -> (String, Callback) {
        self.scripts
            .built
            .recv_timeout(BOUND)
            .expect("no session was built")
    }

    /// Waits until the steps noted satisfy `done`, at most `bound`.
    fn wait_within(&self, bound: Duration, done: impl Fn(&[Step]) -> bool) {
        let deadline = Instant::now() + bound;
        while !done(&steps(&self.seen)) {
            let left = deadline.saturating_duration_since(Instant::now());
            let woke = self.steps.recv_timeout(left).is_ok();
            assert!(
                woke || done(&steps(&self.seen)),
                "the owner did not get there: {:?}",
                steps(&self.seen)
            );
        }
    }

    fn wait_step(&self, step: Step) {
        self.wait_within(BOUND, |steps| steps.contains(&step));
    }

    /// Sends a listing check, waiting (bounded) while the channel is full.
    fn send_check(&mut self) {
        let deadline = Instant::now() + BOUND;
        while (self.camera().owner.commands)
            .try_send(Command::CheckListed)
            .is_err()
        {
            assert!(Instant::now() < deadline, "the owner took no command");
            let _ = self.steps.recv_timeout(Duration::from_millis(10));
        }
        self.checks_sent += 1;
    }

    /// Returns once the owner has served every command sent before: it
    /// serves in order, so two checks served mean every run before them
    /// has ended.
    fn settle(&mut self) {
        self.send_check();
        self.send_check();
        let sent = self.checks_sent;
        self.wait_within(BOUND, |steps| count(steps, Step::CheckListed) == sent);
    }

    fn drop_on_thread(&mut self) -> JoinHandle<()> {
        let camera = self.camera.take().unwrap();
        std::thread::spawn(move || drop(camera))
    }

    fn drop_camera(&mut self) {
        drop(self.camera.take());
    }

    /// Waits until the receiver says `Other` (the publisher is gone).
    fn wait_closed(&mut self) {
        let deadline = Instant::now() + 2 * BOUND;
        while self.receiver.next_frame(BOUND).err() != Some(other()) {
            assert!(Instant::now() < deadline, "the receivers were not closed");
        }
    }

    /// The first error the receiver gets that is not a timeout: it waits on
    /// the receiver itself, so it returns once the owner has posted an
    /// error (the reset's timeout of a reopen is passed over).
    fn next_error_but_timeout(&mut self) -> Option<StageError> {
        let deadline = Instant::now() + 2 * BOUND;
        loop {
            let error = self.receiver.next_frame(BOUND).err();
            if error != Some(timeout()) {
                return error;
            }
            assert!(
                Instant::now() < deadline,
                "only timeouts reached the receiver"
            );
        }
    }

    /// Waits until the owner has ended (its `closed` signal).
    fn wait_ended(&self) {
        self.camera()
            .owner
            .closed
            .as_ref()
            .expect("the receiver stays until an end takes it")
            .recv_timeout(BOUND)
            .expect("the owner did not end");
    }
}

fn short_sample() -> IMFSample {
    let bytes = picture_bytes(Packing::Nv12, WIDTH as usize);
    sample_of(&[&memory_buffer(&bytes, bytes.len() - 1)])
}

/// Far past any clock read of a test: inside the warm-up whatever the
/// clock says.
fn far_future() -> CaptureTime {
    CaptureTime::from_duration(capture_now().as_duration() + Duration::from_secs(3600))
}

fn shut_down_steps(steps: &[Step]) -> bool {
    steps.iter().any(|step| {
        matches!(
            step,
            Step::ShutDownSource
                | Step::ShutDownActivation
                | Step::StopMediaFoundation
                | Step::ReleaseGuard
        )
    })
}

/// The steps after the last `step`.
fn after(steps: &[Step], step: Step) -> Vec<Step> {
    let at = steps.iter().rposition(|noted| *noted == step).unwrap();
    steps[at + 1..].to_vec()
}

// --- the binding tests --------------------------------------------------------

#[test]
fn a_reopen_after_the_camera_dropped_opens_nothing() {
    let _flag = open_flag();
    // The owner is still inside its serving loop when the drop begins.
    let (also, held) = hold(Step::CheckListed, 1, false);
    let mut owned = open_owned(vec![scripted()], also, FLUSH_BOUND, true);
    let reopen = Arc::clone(&owned.camera().reopen);
    owned.send_check();
    held.reached();
    let dropper = owned.drop_on_thread();
    owned.wait_closed();
    owned.ask(ReopenCause::User);
    assert_eq!(reopen.asked(), 0);
    held.release();
    owned.wait_step(Step::ReleaseGuard);
    dropper.join().unwrap();
    assert_eq!(owned.count(Step::Reopen), 0);
    assert_eq!(owned.builds(), 1);
    // A handle kept past the drop, and then past every other holder.
    let mut owned = plain(1);
    let reopen = Arc::clone(&owned.camera().reopen);
    owned.drop_camera();
    owned.ask(ReopenCause::User);
    assert_eq!(reopen.asked(), 0);
    drop(reopen);
    owned.ask(ReopenCause::User);
    assert_eq!(owned.count(Step::Reopen), 0);
    assert_eq!(owned.count(Step::LookUp), 0);
    assert_eq!(owned.builds(), 1);
    assert_eq!(owned.next().err(), Some(other()));
    // An ask while the drop's close is held at its first step.
    let (also, held) = hold(Step::TakePublisher, 1, false);
    let mut owned = open_owned(vec![scripted()], also, FLUSH_BOUND, true);
    let dropper = owned.drop_on_thread();
    held.reached();
    owned.ask(ReopenCause::User);
    held.release();
    dropper.join().unwrap();
    owned.wait_step(Step::ReleaseGuard);
    assert_eq!(owned.count(Step::Reopen), 0);
    assert_eq!(owned.builds(), 1);
    assert_eq!(owned.next().err(), Some(other()));
}

#[test]
fn the_same_request_without_the_drop_builds_once() {
    let mut owned = plain(3);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::Reopen), 1);
}

#[test]
fn the_first_frame_after_a_reopen_has_a_new_generation() {
    let _mf = MediaFoundationForTest::start();
    let mut owned = plain(2);
    let (_, first) = owned.next_built();
    deliver_to(&interface(first), S_OK, 0, Some(&nv12_sample()));
    let before = owned.next().unwrap().stamp().generation();
    // A receiver's timeout marks the stream as not delivering.
    assert_eq!(owned.next().err(), Some(timeout()));
    owned.ask(ReopenCause::User);
    owned.settle();
    let (_, second) = owned.next_built();
    assert_eq!(owned.next().err(), Some(timeout()));
    // The same packing and size as before: only the reset starts a
    // generation.
    deliver_to(&interface(second), S_OK, 0, Some(&nv12_sample()));
    let after = owned.next().unwrap().stamp().generation();
    assert_ne!(before, after);
}

// --- the fence ------------------------------------------------------------------

#[test]
fn a_callback_of_the_old_reader_publishes_nothing_after_a_reopen() {
    let _mf = MediaFoundationForTest::start();
    let mut owned = plain(2);
    let (_, first) = owned.next_built();
    let first = interface(first);
    owned.ask(ReopenCause::User);
    owned.settle();
    let (_, second) = owned.next_built();
    assert_eq!(owned.next().err(), Some(timeout()));
    deliver_to(&first, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(owned.next().err(), Some(timeout()));
    deliver_to(&interface(second), S_OK, 0, Some(&nv12_sample()));
    assert!(owned.next().is_ok());
}

#[test]
fn a_callback_entered_before_the_session_advances_publishes_nothing_after_it() {
    let second = scripted();
    let requests = Arc::clone(&second.requests);
    let mut owned = open_owned(vec![scripted(), second], |_| {}, FLUSH_BOUND, false);
    let (_, first) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Entered, 0);
    let delivering = std::thread::spawn(move || {
        let _mf = MediaFoundationForTest::start();
        deliver_to(&interface(first), S_OK, 0, Some(&nv12_sample()));
    });
    held.reached();
    owned.ask(ReopenCause::User);
    let _ = owned.next_built();
    owned.settle();
    let made = requests.load(SeqCst);
    held.release();
    delivering.join().unwrap();
    assert_eq!(owned.next().err(), Some(timeout()));
    assert_eq!(owned.next().err(), Some(timeout()));
    assert_eq!(requests.load(SeqCst), made);
}

/// Session 0's callback holds just before the publisher's lock while the
/// session advances under it: the owner's own order waits for running
/// callbacks, so only the comparison under the lock can stop this one.
#[test]
fn an_old_callback_that_compared_before_the_advance_publishes_nothing() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    let held = hold_callback(&rig.shared, Stall::Publishing, 0);
    let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
    let delivering = std::thread::spawn(move || {
        let _mf = MediaFoundationForTest::start();
        deliver_to(
            &callback_for(&shared, &session),
            S_OK,
            0,
            Some(&nv12_sample()),
        );
    });
    held.reached();
    rig.shared.advance(&rig.counts);
    held.release();
    delivering.join().unwrap();
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
}

#[test]
fn an_old_callback_that_compared_before_the_advance_fails_nothing() {
    let mut rig = rig(ready(), Packing::Nv12, None);
    let held = hold_callback(&rig.shared, Stall::Publishing, 0);
    let (shared, session) = (Arc::clone(&rig.shared), Arc::clone(&rig.session));
    let delivering = std::thread::spawn(move || {
        deliver_to(&callback_for(&shared, &session), E_FAIL, 0, None);
    });
    held.reached();
    rig.shared.advance(&rig.counts);
    held.release();
    delivering.join().unwrap();
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert_eq!(next(&mut rig).err(), Some(timeout()));
}

#[test]
fn an_old_callback_cannot_ask_the_new_reader_for_a_sample() {
    let mf = MediaFoundationForTest::start();
    let rig = bare_rig(mf.ready, Packing::Nv12);
    let requests = Arc::clone(&rig.requests);
    rig.shared.put_reader(
        1,
        Requester::Scripted(Script {
            on_request: Box::new(move || {
                requests.fetch_add(1, SeqCst);
                Ok(())
            }),
            current: Some(layout(Packing::Yuy2, None)),
            ..Script::default()
        }),
    );
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver(&rig, S_OK, changed, Some(&nv12_sample()));
    assert_eq!(rig.requests.load(SeqCst), 0);
    assert_eq!(rig.shared.last_layout(), Some(layout(Packing::Nv12, None)));
}

#[test]
fn an_old_sessions_error_neither_marks_nor_stops_the_new_one() {
    let mf = MediaFoundationForTest::start();
    let mut rig = bare_rig(mf.ready, Packing::Nv12);
    rig.shared.advance(&rig.counts);
    let newer = Arc::new(Session::new(1));
    let requests = Arc::clone(&rig.requests);
    rig.shared.put_reader(
        1,
        Requester::Scripted(Script {
            on_request: Box::new(move || {
                requests.fetch_add(1, SeqCst);
                Ok(())
            }),
            ..Script::default()
        }),
    );
    deliver(&rig, E_FAIL, 0, None);
    assert!(!newer.stopped());
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    // The hook answers nothing for the new session.
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    deliver_to(
        &callback_for(&rig.shared, &newer),
        S_OK,
        0,
        Some(&nv12_sample()),
    );
    assert!(next(&mut rig).is_ok());
    assert_eq!(rig.requests.load(SeqCst), 1);
}

#[test]
fn an_old_callback_does_not_clear_the_new_sessions_pending_read() {
    let mf = MediaFoundationForTest::start();
    let rig = bare_rig(mf.ready, Packing::Nv12);
    rig.shared.advance(&rig.counts);
    let newer = Arc::new(Session::new(1));
    rig.shared
        .put_reader(1, Requester::Scripted(Script::default()));
    assert!(rig.shared.request_next(&newer));
    assert!(newer.pending());
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert!(newer.pending());
}

#[test]
fn a_lost_word_of_an_old_session_never_overwrites_the_new_sessions_kind() {
    use CaptureErrorKind::{Busy, Other};
    let lost = Lost::default();
    lost.advance();
    assert_eq!(lost.set(1, Busy), Busy);
    lost.set(0, Other);
    assert_eq!(lost.get(), Some(Busy));
    // An old session's kind alone reads as none.
    let lost = Lost::default();
    lost.advance();
    lost.set(0, Other);
    assert_eq!(lost.get(), None);
}

#[test]
fn a_lost_kind_does_not_survive_a_reopen() {
    let mut owned = plain(2);
    let (_, first) = owned.next_built();
    let failed = MF_E_HW_MFT_FAILED_START_STREAMING;
    deliver_to(
        &interface(first),
        failed,
        has(MF_SOURCE_READERF_ERROR),
        None,
    );
    assert_eq!(owned.next().err(), Some(busy()));
    assert_eq!(owned.next().err(), Some(busy()));
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.next().err(), Some(timeout()));
    assert_eq!(owned.next().err(), Some(timeout()));
}

#[test]
fn a_callback_still_running_holds_the_drain_until_its_bound() {
    let mut owned = open_owned(
        vec![scripted(), scripted()],
        |_| {},
        Duration::from_millis(50),
        false,
    );
    let (_, first) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Counted, 0);
    let delivering = std::thread::spawn(move || {
        deliver_to(&interface(first), S_OK, 0, None);
    });
    held.reached();
    owned.ask(ReopenCause::User);
    owned.wait_step(Step::Leak);
    assert_eq!(owned.count(Step::Drained), 0);
    held.release();
    delivering.join().unwrap();
    owned.drop_camera();
}

#[test]
fn a_callback_that_returns_inside_the_bound_lets_the_drain_finish() {
    let mut owned = plain(2);
    let (_, first) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Counted, 0);
    let delivering = std::thread::spawn(move || {
        deliver_to(&interface(first), S_OK, 0, None);
    });
    held.reached();
    owned.ask(ReopenCause::User);
    owned.wait_step(Step::Flush);
    held.release();
    // Far under the flush bound: the callback's return wakes the drain.
    let soon = FLUSH_BOUND / 2;
    owned.wait_within(soon, |steps| steps.contains(&Step::Drained));
    delivering.join().unwrap();
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::Leak), 0);
}

// --- the drop's contract across reopens ---------------------------------------

#[test]
fn a_drop_after_two_reopens_closes_the_receivers_at_once() {
    let _flag = open_flag();
    let _mf = MediaFoundationForTest::start();
    let sessions = (0..3).map(|_| scripted()).collect();
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, true);
    let _ = owned.next_built();
    owned.ask(ReopenCause::User);
    owned.settle();
    let (_, second) = owned.next_built();
    assert_eq!(owned.next().err(), Some(timeout()));
    deliver_to(&interface(second), S_OK, 0, Some(&nv12_sample()));
    assert!(owned.next().is_ok());
    assert_eq!(owned.next().err(), Some(timeout()));
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
    owned.drop_camera();
    assert_eq!(owned.next().err(), Some(other()));
    let steps = steps(&owned.seen);
    assert_eq!(count(&steps, Step::TakePublisher), 1, "{steps:?}");
    assert_eq!(steps.last(), Some(&Step::ReleaseGuard));
    assert!(OpenGuard::acquire().is_ok());
}

/// The second session's builder is held; the drop happens meanwhile.
fn held_in_the_second_build() -> (Owned, mpsc::Sender<()>, Arc<AtomicUsize>) {
    let (go, stall) = mpsc::channel();
    let mut second = scripted();
    second.stall = Some(stall);
    let requests = Arc::clone(&second.requests);
    let owned = open_owned(vec![scripted(), second], |_| {}, FLUSH_BOUND, true);
    (owned, go, requests)
}

#[test]
fn no_frame_reaches_a_receiver_after_the_drop_returned_while_a_rebuild_finishes() {
    let _flag = open_flag();
    let _mf = MediaFoundationForTest::start();
    let (mut owned, go, requests) = held_in_the_second_build();
    let _ = owned.next_built();
    owned.ask(ReopenCause::User);
    let (_, built) = owned.next_built();
    let dropper = owned.drop_on_thread();
    owned.wait_closed();
    go.send(()).unwrap();
    owned.wait_step(Step::ReleaseGuard);
    dropper.join().unwrap();
    assert_eq!(requests.load(SeqCst), 0);
    deliver_to(&interface(built), S_OK, 0, Some(&nv12_sample()));
    assert_eq!(owned.next().err(), Some(other()));
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn a_build_that_returns_after_the_drop_is_released_with_no_request() {
    let _flag = open_flag();
    let (mut owned, go, requests) = held_in_the_second_build();
    let _ = owned.next_built();
    owned.ask(ReopenCause::User);
    let _ = owned.next_built();
    let dropper = owned.drop_on_thread();
    owned.wait_closed();
    go.send(()).unwrap();
    owned.wait_step(Step::ReleaseGuard);
    dropper.join().unwrap();
    assert_eq!(
        after(&steps(&owned.seen), Step::LookUp),
        [
            Step::TakeReader,
            Step::ReleaseReader,
            Step::TakePublisher,
            Step::TakeReader,
            Step::StopMediaFoundation,
            Step::LeaveApartment,
            Step::ReleaseGuard,
        ]
    );
    assert_eq!(requests.load(SeqCst), 0);
}

/// A frame session 0 is publishing when the reopen starts: the drain
/// waits for it, so it is handed over before the reset, in the old
/// generation, and the reset's `Timeout` follows it.
#[test]
fn a_frame_in_publication_when_a_reopen_starts_holds_the_drain_and_precedes_the_reset() {
    let _mf = MediaFoundationForTest::start();
    let (also, drained) = hold(Step::Drained, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    let (_, first) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Publishing, 0);
    let publishing = std::thread::spawn(move || {
        let _mf = MediaFoundationForTest::start();
        deliver_to(&interface(first), S_OK, 0, Some(&nv12_sample()));
    });
    held.reached();
    owned.ask(ReopenCause::User);
    owned.wait_step(Step::Flush);
    assert_eq!(owned.count(Step::Drained), 0);
    held.release();
    drained.reached();
    publishing.join().unwrap();
    let before = owned.next().unwrap().stamp().generation();
    drained.release();
    owned.settle();
    assert_eq!(owned.next().err(), Some(timeout()));
    let (_, second) = owned.next_built();
    deliver_to(&interface(second), S_OK, 0, Some(&nv12_sample()));
    let after = owned.next().unwrap().stamp().generation();
    assert_ne!(before, after);
}

#[test]
fn diagnostics_after_a_reopen_keep_counting() {
    let _mf = MediaFoundationForTest::start();
    let mut owned = plain(2);
    let (_, first) = owned.next_built();
    deliver_to(&interface(first), S_OK, 0, Some(&short_sample()));
    owned.ask(ReopenCause::User);
    owned.settle();
    let (_, second) = owned.next_built();
    deliver_to(&interface(second), S_OK, 0, Some(&short_sample()));
    let diagnostics = camera_diagnostics(owned.camera()).unwrap();
    assert_eq!(diagnostics.out_of_bounds, 2);
}

#[test]
fn the_publisher_outlives_a_reopen() {
    let _mf = MediaFoundationForTest::start();
    let mut owned = plain(2);
    let _ = owned.next_built();
    owned.ask(ReopenCause::User);
    owned.settle();
    assert!(owned.camera().shared.has_publisher());
    let (_, second) = owned.next_built();
    assert_eq!(owned.next().err(), Some(timeout()));
    deliver_to(&interface(second), S_OK, 0, Some(&nv12_sample()));
    assert!(owned.next().is_ok());
}

#[test]
fn a_close_waits_for_a_running_callback_after_an_accepted_flush() {
    let mut owned = open_owned(vec![scripted()], |_| {}, Duration::from_millis(50), false);
    let (_, first) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Counted, 0);
    let delivering = std::thread::spawn(move || {
        deliver_to(&interface(first), S_OK, 0, None);
    });
    held.reached();
    owned.drop_camera();
    owned.wait_step(Step::Leak);
    let steps = steps(&owned.seen);
    assert!(!shut_down_steps(&steps), "{steps:?}");
    assert_eq!(count(&steps, Step::ReleaseReader), 0);
    held.release();
    delivering.join().unwrap();
}

#[test]
fn a_close_finishes_when_the_running_callback_returns() {
    let _flag = open_flag();
    let mut owned = open_owned(vec![scripted()], |_| {}, FLUSH_BOUND, true);
    let (_, first) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Counted, 0);
    let delivering = std::thread::spawn(move || {
        deliver_to(&interface(first), S_OK, 0, None);
    });
    held.reached();
    let dropper = owned.drop_on_thread();
    owned.wait_step(Step::Flush);
    held.release();
    owned.wait_step(Step::ReleaseGuard);
    dropper.join().unwrap();
    delivering.join().unwrap();
    assert_eq!(
        after(&steps(&owned.seen), Step::Flush),
        [
            Step::ReleaseReader,
            Step::StopMediaFoundation,
            Step::LeaveApartment,
            Step::ReleaseGuard,
        ]
    );
}

#[test]
fn no_sample_is_requested_after_the_drop_flag() {
    let mf = MediaFoundationForTest::start();
    let rig = rig(mf.ready, Packing::Nv12, None);
    rig.closed.store(true, SeqCst);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert_eq!(rig.requests.load(SeqCst), 0);
}

#[test]
fn a_first_open_the_builder_refuses_closes_before_answering() {
    let _flag = open_flag();
    let mut first = scripted();
    let refused = StageError::capture(CaptureErrorKind::Permission);
    first.result = Err(refused);
    let (trace, seen, _steps) = watched(|_| {});
    let (seams, _scripts) = scripted_seams(vec![first], &["A"], FLUSH_BOUND);
    let start = OwnerStart {
        trace,
        seams,
        guard: Some(OpenGuard::acquire().unwrap()),
        ask: ask_nothing,
    };
    let device = DeviceId(String::from("A"));
    let opened = start_owner(ready(), &device, frame_request(), BOUND, start);
    assert_eq!(opened.err(), Some(refused));
    assert_eq!(steps(&seen).last(), Some(&Step::ReleaseGuard));
    assert!(OpenGuard::acquire().is_ok());
}

// --- the drop's first conditions ---------------------------------------------

/// Drops the camera of `owned`, held at a step by `held`, then lets the
/// owner go on and waits for its close to end.
fn drop_while_held(owned: &mut Owned, held: &Held) {
    held.reached();
    let dropper = owned.drop_on_thread();
    owned.wait_closed();
    held.release();
    owned.wait_step(Step::ReleaseGuard);
    dropper.join().unwrap();
}

#[test]
fn a_drop_before_the_drain_begins_no_drain() {
    let _flag = open_flag();
    let (also, held) = hold(Step::Reopen, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, true);
    owned.ask(ReopenCause::User);
    drop_while_held(&mut owned, &held);
    assert_eq!(owned.count(Step::Flush), 1);
    for step in [Step::Drained, Step::Reset, Step::LookUp] {
        assert_eq!(owned.count(step), 0, "{step:?}");
    }
}

#[test]
fn a_drop_before_the_look_up_begins_no_activation() {
    let _flag = open_flag();
    let (also, held) = hold(Step::Reset, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, true);
    owned.ask(ReopenCause::User);
    drop_while_held(&mut owned, &held);
    assert_eq!(owned.count(Step::LookUp), 0);
    assert_eq!(owned.builds(), 1);
}

#[test]
fn a_drop_during_a_reopen_ends_closed_and_releases_the_guard() {
    let _flag = open_flag();
    let (also, held) = hold(Step::LookUp, 1, false);
    let second = scripted();
    let requests = Arc::clone(&second.requests);
    let mut owned = open_owned(vec![scripted(), second], also, FLUSH_BOUND, true);
    owned.ask(ReopenCause::User);
    drop_while_held(&mut owned, &held);
    assert_eq!(steps(&owned.seen).last(), Some(&Step::ReleaseGuard));
    assert_eq!(owned.next().err(), Some(other()));
    assert_eq!(requests.load(SeqCst), 0);
    assert!(OpenGuard::acquire().is_ok());
}

// --- the drain ------------------------------------------------------------------

/// An owner whose first session's flush never comes, with a 20 ms bound.
fn never_flushing(also: impl Fn(Step) + Send + Sync + 'static) -> Owned {
    let mut first = scripted();
    first.flush = Flush::Never;
    open_owned(
        vec![first, scripted()],
        also,
        Duration::from_millis(20),
        false,
    )
}

#[test]
fn a_reopen_whose_flush_never_comes_leaks_and_later_asks_do_nothing() {
    let (also, held) = hold(Step::Flush, 1, false);
    let mut owned = never_flushing(also);
    owned.ask(ReopenCause::Device);
    held.reached();
    // A stronger cause while the flush is pending joins nothing after the
    // leak.
    owned.ask(ReopenCause::User);
    held.release();
    owned.wait_ended();
    let steps = steps(&owned.seen);
    assert_eq!(
        steps[steps.len() - 5..],
        [
            Step::Reopen,
            Step::TakeReader,
            Step::Flush,
            Step::TakePublisher,
            Step::Leak,
        ]
    );
    assert_eq!(owned.builds(), 1);
    assert_eq!(owned.next().err(), Some(other()));
    owned.ask(ReopenCause::User);
    assert_eq!(owned.builds(), 1);
    assert!(!owned.reopening());
    owned.drop_camera();
    let steps = super::steps(&owned.seen);
    assert_eq!(steps.last(), Some(&Step::Leak));
    assert!(!shut_down_steps(&steps), "{steps:?}");
    assert_eq!(count(&steps, Step::Reset) + count(&steps, Step::LookUp), 0);
}

#[test]
fn a_refused_flush_with_nothing_outstanding_still_reopens() {
    let mut first = scripted();
    first.flush = Flush::Refused;
    let mut owned = open_owned(vec![first, scripted()], |_| {}, FLUSH_BOUND, false);
    let (_, callback) = owned.next_built();
    // The open's request is answered, with the error flag: nothing is
    // outstanding.
    deliver_to(
        &interface(callback),
        S_OK,
        has(MF_SOURCE_READERF_ERROR),
        None,
    );
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::Drained), 1);
}

/// An unplug: the session's last callback is still finishing (inside
/// `lose`) when the flush is refused. The callback returns only once the
/// owner has begun its wait (`Step::Idle`); the drain then holds.
#[test]
fn a_refused_flush_while_a_callback_finishes_waits_for_it_and_reopens() {
    let mut first = scripted();
    first.flush = Flush::Refused;
    let mut owned = open_owned(vec![first, scripted()], |_| {}, FLUSH_BOUND, false);
    let (_, callback) = owned.next_built();
    let held = hold_callback(&owned.camera().shared, Stall::Counted, 0);
    // It answers the open's request, so no read is outstanding.
    let finishing = std::thread::spawn(move || {
        deliver_to(&interface(callback), E_FAIL, 0, None);
    });
    held.reached();
    owned.ask(ReopenCause::User);
    owned.wait_step(Step::Idle);
    held.release();
    owned.wait_step(Step::Drained);
    finishing.join().unwrap();
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::Leak), 0);
}

#[test]
fn a_panic_during_the_drain_shuts_nothing_down_under_a_reader() {
    let flushes = AtomicUsize::new(0);
    let mut owned = open_owned(
        vec![scripted(), scripted()],
        move |step| {
            if step == Step::Flush && flushes.fetch_add(1, SeqCst) == 0 {
                panic!("planted in the drain");
            }
        },
        FLUSH_BOUND,
        false,
    );
    owned.ask(ReopenCause::User);
    owned.wait_ended();
    let steps = steps(&owned.seen);
    assert_eq!(
        after(&steps, Step::Flush),
        [Step::TakePublisher, Step::Leak]
    );
    assert!(!shut_down_steps(&steps), "{steps:?}");
    assert!(!owned.reopening());
    assert_eq!(owned.next().err(), Some(other()));
}

// --- the request ---------------------------------------------------------------

#[test]
fn requests_while_one_is_queued_count_as_one() {
    let (also, held) = hold(Step::CheckListed, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    owned.send_check();
    held.reached();
    for _ in 0..3 {
        owned.ask(ReopenCause::User);
    }
    held.release();
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::Reopen), 1);
}

#[test]
fn a_request_made_while_a_check_is_queued_still_runs() {
    let (also, held) = hold(Step::CheckListed, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    owned.send_check();
    held.reached();
    // Fills the channel: the request's wake is refused.
    owned.send_check();
    owned.ask(ReopenCause::User);
    held.release();
    owned.settle();
    assert_eq!(owned.builds(), 2);
}

#[test]
fn a_request_made_while_a_reopen_runs_joins_it() {
    let (also, held) = hold(Step::LookUp, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    held.reached();
    owned.ask(ReopenCause::User);
    held.release();
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::Reopen), 1);
}

#[test]
fn a_stronger_request_during_a_pass_that_did_nothing_runs_after_it() {
    let _mf = MediaFoundationForTest::start();
    // Frames arrive: the first pass does nothing.
    let (also, held) = hold(Step::Reopen, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    let (_, first) = owned.next_built();
    deliver_to(&interface(first), S_OK, 0, Some(&nv12_sample()));
    owned.ask(ReopenCause::Permission);
    held.reached();
    owned.ask(ReopenCause::User);
    held.release();
    owned.settle();
    assert_eq!(owned.count(Step::Reopen), 2);
    assert_eq!(owned.builds(), 1);
    // Nothing arrives: the first pass acts, and the stronger cause joins it.
    let (also, held) = hold(Step::Reopen, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    owned.ask(ReopenCause::Permission);
    held.reached();
    owned.ask(ReopenCause::User);
    held.release();
    owned.settle();
    assert_eq!(owned.count(Step::Reopen), 1);
    assert_eq!(owned.builds(), 2);
}

#[test]
fn a_reopen_never_blocks_its_caller() {
    let (also, held) = hold(Step::LookUp, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    held.reached();
    // The owner is held and its channel full.
    owned.send_check();
    let other_handle = MediaFoundation.reopener(owned.camera()).unwrap();
    let (done, returned) = mpsc::channel();
    std::thread::spawn(move || {
        (other_handle.ask)(ReopenCause::User);
        let _ = (other_handle.reopening)();
        let _ = done.send(());
    });
    returned
        .recv_timeout(BOUND)
        .expect("ask blocked its caller");
    held.release();
    owned.settle();
    assert_eq!(owned.builds(), 2);
}

#[test]
fn the_strongest_cause_wins_the_merge() {
    use ReopenCause::{Device, Permission, User};
    assert!(rank(Permission) < rank(Device) && rank(Device) < rank(User));
    for cause in [Permission, Device, User] {
        assert_eq!(cause_of(rank(cause)), Some(cause));
    }
    assert_eq!(cause_of(0), None);
    let rig = bare_rig(ready(), Packing::Nv12);
    let reopen = rig_reopen(&rig);
    for cause in [Device, User, Permission] {
        assert!(reopen.ask(cause));
    }
    assert_eq!(reopen.asked(), rank(User));
}

// --- panics ---------------------------------------------------------------------

#[test]
fn a_panicking_reopen_closes_the_camera_and_later_asks_do_nothing() {
    let _flag = open_flag();
    let mut second = scripted();
    second.panic = true;
    let mut owned = open_owned(vec![scripted(), second], |_| {}, FLUSH_BOUND, true);
    owned.ask(ReopenCause::User);
    owned.wait_ended();
    assert_eq!(
        after(&steps(&owned.seen), Step::LookUp),
        [
            Step::TakePublisher,
            Step::TakeReader,
            Step::StopMediaFoundation,
            Step::LeaveApartment,
            Step::ReleaseGuard,
        ]
    );
    assert_eq!(owned.next().err(), Some(other()));
    owned.ask(ReopenCause::User);
    assert_eq!(owned.builds(), 2);
    assert!(!owned.reopening());
    owned.drop_camera();
    assert!(OpenGuard::acquire().is_ok());
}

#[test]
fn a_request_queued_when_the_owner_ends_by_a_serving_panic_reads_not_reopening() {
    let _flag = open_flag();
    let (also, held) = hold(Step::CheckListed, 1, true);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, true);
    owned.send_check();
    held.reached();
    owned.ask(ReopenCause::User);
    assert!(owned.reopening());
    held.release();
    owned.wait_ended();
    assert!(!owned.reopening());
    assert_eq!(owned.next().err(), Some(other()));
}

#[test]
fn a_closed_camera_is_not_reopening() {
    // A request set when the drop begins.
    let (also, held) = hold(Step::CheckListed, 1, false);
    let mut owned = open_owned(vec![scripted(), scripted()], also, FLUSH_BOUND, false);
    owned.send_check();
    held.reached();
    owned.ask(ReopenCause::User);
    assert!(owned.reopening());
    let dropper = owned.drop_on_thread();
    owned.wait_closed();
    assert!(!owned.reopening());
    held.release();
    dropper.join().unwrap();
    assert!(!owned.reopening());
    // After a drain that leaked.
    let owned = never_flushing(|_| {});
    owned.ask(ReopenCause::User);
    owned.wait_ended();
    assert!(!owned.reopening());
}

// --- the device ----------------------------------------------------------------

fn listing_of(ids: &[&str]) -> Vec<Listed> {
    ids.iter()
        .map(|id| Listed {
            device: device(id, ""),
            activation: None,
        })
        .collect()
}

#[test]
fn the_choice_follows_its_table() {
    use ReopenCause::{Device, Permission, User};
    let chosen = |ids: &[&str], cause| choose(listing_of(ids), "A", cause).map(|f| f.device.id.0);
    let a = Some(String::from("A"));
    for cause in [None, Some(Device), Some(Permission), Some(User)] {
        // The same link wins over the first listed.
        assert_eq!(chosen(&["B", "A", "C"], cause), a, "{cause:?}");
        assert_eq!(chosen(&["A"], cause), a, "{cause:?}");
        assert_eq!(chosen(&[], cause), None, "{cause:?}");
    }
    for cause in [None, Some(Device), Some(Permission)] {
        assert_eq!(chosen(&["B", "C"], cause), None, "{cause:?}");
    }
    assert_eq!(chosen(&["B", "C"], Some(User)), Some(String::from("B")));
}

#[test]
fn the_choosing_cause_follows_its_table() {
    use ReopenCause::{Device, Permission, User};
    for strongest in [User, Device, Permission] {
        assert_eq!(
            choosing_cause(WhenGone::OpenDefault, strongest),
            Some(strongest)
        );
        assert_eq!(choosing_cause(WhenGone::NotFound, strongest), None);
    }
}

/// The look-up chooses with the strongest cause merged by the time the
/// listing has answered, so a user's request that joins a device's pass,
/// even while the listing runs, keeps its fallback.
#[test]
fn a_user_request_during_a_device_pass_gets_the_fallback() {
    let mut owned = plain(2);
    let _ = owned.next_built();
    owned.list(&["B"]);
    let listing = owned.pause_listing();
    owned.ask(ReopenCause::Device);
    listing.reached();
    owned.ask(ReopenCause::User);
    listing.release();
    owned.settle();
    let (link, _) = owned.next_built();
    assert_eq!(link, "B");
}

#[test]
fn a_user_request_for_a_gone_link_opens_the_default_device() {
    let mut owned = plain(2);
    let _ = owned.next_built();
    owned.list(&["C", "B"]);
    owned.ask(ReopenCause::User);
    owned.settle();
    let (link, _) = owned.next_built();
    assert_eq!(link, "C");
}

#[test]
fn a_device_or_permission_request_for_a_gone_link_fails_not_found() {
    for when_gone in [WhenGone::OpenDefault, WhenGone::NotFound] {
        for cause in [ReopenCause::Device, ReopenCause::Permission] {
            let mut owned = plain_when_gone(2, when_gone);
            owned.list(&["B"]);
            let looked = owned.count(Step::LookUp);
            owned.ask(cause);
            owned.settle();
            let case = format!("{when_gone:?} {cause:?}");
            assert_eq!(owned.count(Step::LookUp), looked + 1, "{case}");
            assert_eq!(owned.next().err(), Some(not_found()), "{case}");
            assert_eq!(owned.next().err(), Some(not_found()), "{case}");
            assert_eq!(owned.builds(), 1, "{case}");
        }
    }
}

// --- a camera the user chose (`WhenGone::NotFound`) ------------------------------

#[test]
fn when_gone_not_found_reports_not_found_on_a_user_reopen() {
    let mut owned = plain_when_gone(2, WhenGone::NotFound);
    owned.list(&["B"]);
    let looked = owned.count(Step::LookUp);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.count(Step::LookUp), looked + 1);
    assert_eq!(owned.next().err(), Some(not_found()));
    assert_eq!(owned.next().err(), Some(not_found()));
    assert_eq!(owned.builds(), 1);
}

/// A user's request merged into a device's pass while its listing runs
/// opens no other camera either.
#[test]
fn when_gone_not_found_a_user_cause_merged_before_the_listing_returns_opens_no_other_camera() {
    let mut owned = plain_when_gone(2, WhenGone::NotFound);
    let _ = owned.next_built();
    owned.list(&["B"]);
    let listing = owned.pause_listing();
    let looked = owned.count(Step::LookUp);
    owned.ask(ReopenCause::Device);
    listing.reached();
    owned.ask(ReopenCause::User);
    listing.release();
    owned.settle();
    assert_eq!(owned.count(Step::LookUp), looked + 1);
    assert_eq!(owned.builds(), 1);
    assert_eq!(owned.next().err(), Some(not_found()));
}

#[test]
fn when_gone_not_found_still_reopens_the_same_camera_on_a_user_reopen() {
    let _mf = MediaFoundationForTest::start();
    let mut owned = plain_when_gone(2, WhenGone::NotFound);
    let (link, _) = owned.next_built();
    assert_eq!(link, "A");
    owned.ask(ReopenCause::User);
    owned.settle();
    let (link, second) = owned.next_built();
    assert_eq!(link, "A");
    deliver_to(&interface(second), S_OK, 0, Some(&nv12_sample()));
    assert!(owned.next().is_ok());
}

#[test]
fn when_gone_not_found_a_device_arrival_reopens_the_chosen_camera_when_it_returns() {
    let mut owned = plain_when_gone(2, WhenGone::NotFound);
    let _ = owned.next_built();
    owned.list(&["B"]);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(not_found()));
    assert_eq!(owned.builds(), 1);
    owned.list(&["B", "A"]);
    owned.ask(ReopenCause::Device);
    owned.settle();
    let (link, _) = owned.next_built();
    assert_eq!(link, "A");
}

#[test]
fn a_user_request_with_nothing_listed_fails_not_found() {
    let mut owned = plain(2);
    owned.list(&[]);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(not_found()));
    assert_eq!(owned.builds(), 1);
}

#[test]
fn after_a_fallback_the_listing_check_asks_for_the_new_link() {
    let mut owned = plain(2);
    owned.list(&["C", "B"]);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(timeout()));
    owned.list(&["C"]);
    owned.settle();
    assert_eq!(owned.next().err(), Some(timeout()));
}

#[test]
fn the_listing_check_never_falls_back_to_another_device() {
    let mut owned = plain(1);
    owned.list(&["B"]);
    owned.settle();
    assert_eq!(owned.next().err(), Some(not_found()));
}

#[test]
fn a_listing_error_never_latches_not_found() {
    let mut owned = plain(2);
    owned.fail_listing();
    owned.settle();
    assert_eq!(owned.next().err(), Some(timeout()));
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(other()));
    assert_eq!(owned.next().err(), Some(timeout()));
}

// --- the rule and the fact ------------------------------------------------------

#[test]
fn reopen_acts_follows_its_table() {
    // (delivering, gone, warming) -> acts
    for (delivering, gone, warming, acts) in [
        (false, false, false, true),
        (false, true, false, true),
        (false, false, true, false),
        (false, true, true, true),
        (true, false, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, true, true, false),
    ] {
        assert_eq!(
            reopen_acts(delivering, gone, warming),
            acts,
            "{delivering} {gone} {warming}"
        );
    }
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
    // A request queued or running, with no bound.
    assert!(reopening(true, None, 0, 0, at(1_000_000)));
    assert!(reopening(true, acted(1, 1, 0), 9, 9, at(1_000_000)));
    // None acted.
    assert!(!reopening(false, None, 0, 0, at(0)));
    // Acted, unanswered, inside the warm-up; a clock read before it began.
    assert!(reopening(false, acted(3, 2, 100), 3, 2, at(100)));
    assert!(reopening(
        false,
        acted(3, 2, 100),
        3,
        2,
        at(100 + warm_up - 1)
    ));
    assert!(reopening(false, acted(3, 2, 100), 3, 2, at(50)));
    // A frame handed over; an error.
    assert!(!reopening(false, acted(3, 2, 100), 4, 2, at(101)));
    assert!(!reopening(false, acted(3, 2, 100), 3, 3, at(101)));
    // The bound passed with neither.
    assert!(!reopening(false, acted(3, 2, 100), 3, 2, at(100 + warm_up)));
}

#[test]
fn reopening_reads_true_while_a_receiver_times_out() {
    let mut rig = bare_rig(ready(), Packing::Nv12);
    let reopen = rig_reopen(&rig);
    reopen.note_acted(rig.shared.advance(&rig.counts), at(1000));
    for _ in 0..3 {
        assert_eq!(next(&mut rig).err(), Some(timeout()));
    }
    let warm_up = u64::try_from(WARM_UP.as_millis()).unwrap();
    assert!(reopen.reopening_at(at(1000 + warm_up - 1)));
    assert!(!reopen.reopening_at(at(1000 + warm_up)));
}

#[test]
fn a_request_while_frames_arrive_does_nothing() {
    let _mf = MediaFoundationForTest::start();
    let mut owned = plain(2);
    let (_, first) = owned.next_built();
    deliver_to(&interface(first), S_OK, 0, Some(&nv12_sample()));
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 1);
    assert!(owned.next().is_ok());
}

#[test]
fn a_request_before_the_first_open_delivers_acts() {
    let mut owned = plain(2);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 2);
}

#[test]
fn a_request_inside_the_warm_up_does_nothing_unless_unlisted() {
    let mut owned = plain(3);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 2);
    owned.reopen().set_acted_began(far_future());
    owned.ask(ReopenCause::Device);
    owned.settle();
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.count(Step::LookUp), 1);
    owned.list(&[]);
    owned.settle();
    owned.ask(ReopenCause::Device);
    owned.settle();
    assert_eq!(owned.count(Step::LookUp), 2);
}

#[test]
fn after_the_warm_up_a_further_request_acts() {
    let mut owned = plain(3);
    owned.ask(ReopenCause::User);
    owned.settle();
    owned.reopen().set_acted_began(at(0));
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
}

#[test]
fn a_busy_first_sample_is_an_answer_and_the_next_request_acts() {
    let mut owned = plain(3);
    let _ = owned.next_built();
    owned.ask(ReopenCause::User);
    owned.settle();
    owned.reopen().set_acted_began(far_future());
    assert!(owned.reopening());
    let (_, second) = owned.next_built();
    let failed = MF_E_HW_MFT_FAILED_START_STREAMING;
    deliver_to(
        &interface(second),
        failed,
        has(MF_SOURCE_READERF_ERROR),
        None,
    );
    assert!(!owned.reopening());
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
}

/// A layout whose picture has no centred crop to the request's output
/// (`WIDTH` x `HEIGHT`): two rows short, and still inside the sample buffer
/// `nv12_sample` makes, so the publisher refuses it rather than the read
/// skipping it.
fn uncroppable() -> SampleLayout {
    SampleLayout {
        size: size(WIDTH, 4),
        ..layout(Packing::Nv12, None)
    }
}

/// A driver's own type change during the stream to a picture with no
/// centred crop: the publisher refuses it, and that marks the stream as not
/// delivering, so a user's reopen acts while refused pictures keep coming.
/// The mark is read before any `next`, so the timeout hook, which also
/// marks the stream, cannot have run. The error's kind tells the refusal
/// from a stream lost as `Other`, and the next sample requested with no
/// lost kind stored tells it from a session that ended.
#[test]
fn a_refused_picture_marks_the_stream_as_not_delivering() {
    let _mf = MediaFoundationForTest::start();
    let mut first_script = scripted();
    first_script.current = Some(uncroppable());
    let requests = Arc::clone(&first_script.requests);
    let sessions = vec![first_script, scripted()];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    let (_, cb) = owned.next_built();
    let first = interface(cb);
    deliver_to(&first, S_OK, 0, Some(&nv12_sample()));
    assert!(owned.reopen().counts.delivering());
    let before = requests.load(SeqCst);
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver_to(&first, S_OK, changed, Some(&nv12_sample()));
    assert!(!owned.reopen().counts.delivering());
    assert_eq!(requests.load(SeqCst), before + 1);
    assert_eq!(owned.camera().shared.lost_kind(), None);
    assert_eq!(
        owned.next().err(),
        Some(StageError::capture(CaptureErrorKind::FormatNotOffered))
    );
    assert_eq!(owned.camera().shared.skipped.load(SeqCst), 0);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 2);
}

/// A reopened camera whose first picture is refused has answered: the
/// refusal counts as a failure, which ends the warm-up, so the next press
/// acts. The error's kind tells the refusal from a stream lost as `Other`,
/// which would end the warm-up too, and the next sample requested with no
/// lost kind stored tells it from a session that ended.
#[test]
fn a_refused_picture_after_a_reopen_clears_reopening() {
    let _mf = MediaFoundationForTest::start();
    let mut second_script = scripted();
    second_script.current = Some(uncroppable());
    let requests = Arc::clone(&second_script.requests);
    let sessions = vec![scripted(), second_script, scripted()];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    let _ = owned.next_built();
    owned.ask(ReopenCause::User);
    owned.settle();
    owned.reopen().set_acted_began(far_future());
    assert!(owned.reopening());
    let (_, second) = owned.next_built();
    let before = requests.load(SeqCst);
    let changed = has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    deliver_to(&interface(second), S_OK, changed, Some(&nv12_sample()));
    assert!(!owned.reopening());
    assert_eq!(requests.load(SeqCst), before + 1);
    assert_eq!(owned.camera().shared.lost_kind(), None);
    assert_eq!(
        owned.next().err(),
        Some(StageError::capture(CaptureErrorKind::FormatNotOffered))
    );
    assert_eq!(owned.camera().shared.skipped.load(SeqCst), 0);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
}

#[test]
fn the_timeout_hook_marks_the_stream_not_delivering() {
    let mf = MediaFoundationForTest::start();
    let mut rig = rig(mf.ready, Packing::Nv12, None);
    deliver(&rig, S_OK, 0, Some(&nv12_sample()));
    assert!(rig.counts.delivering());
    assert!(next(&mut rig).is_ok());
    assert!(rig.counts.delivering());
    assert_eq!(next(&mut rig).err(), Some(timeout()));
    assert!(!rig.counts.delivering());
}

// --- rebuild and diagnostics --------------------------------------------------

#[test]
fn a_failed_rebuild_fails_the_receivers() {
    let mut second = scripted();
    second.result = Err(busy());
    let sessions = vec![scripted(), second, scripted()];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(busy()));
    assert_eq!(owned.next().err(), Some(timeout()));
    assert!(!owned.reopening());
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
}

#[test]
fn a_failed_rebuild_releases_what_it_built() {
    let mut second = scripted();
    second.result = Err(StageError::capture(CaptureErrorKind::FormatNotOffered));
    second.put_on_error = true;
    let requests = Arc::clone(&second.requests);
    let mut owned = open_owned(vec![scripted(), second], |_| {}, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    owned.settle();
    let after_look_up = after(&steps(&owned.seen), Step::LookUp);
    assert_eq!(after_look_up[..2], [Step::TakeReader, Step::ReleaseReader]);
    assert!(owned.camera().shared.reader.lock().unwrap().is_none());
    assert_eq!(requests.load(SeqCst), 0);
}

#[test]
fn a_refused_first_request_fails_the_receivers_as_other() {
    let mut second = scripted();
    second.refuse_request = true;
    let sessions = vec![scripted(), second, scripted()];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(other()));
    assert_eq!(owned.next().err(), Some(other()));
    assert!(!owned.reopening());
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
}

fn yuy2_configured() -> Configured {
    Configured {
        layout: layout(Packing::Yuy2, None),
        requested_code: *b"YUY2",
        active: ActiveFormat {
            size: size(WIDTH, HEIGHT),
            code: *b"YUY2",
            min_fps: 15.0,
            max_fps: 15.0,
        },
        scaled: false,
    }
}

#[test]
fn diagnostics_follow_the_format_a_reopen_chose() {
    let _mf = MediaFoundationForTest::start();
    let mut second = scripted();
    second.result = Ok(Built::Ready(yuy2_configured()));
    let mut owned = open_owned(vec![scripted(), second], |_| {}, FLUSH_BOUND, false);
    let (_, first) = owned.next_built();
    deliver_to(&interface(first), S_OK, 0, Some(&nv12_sample()));
    assert!(owned.next().is_ok());
    assert_eq!(owned.next().err(), Some(timeout()));
    owned.ask(ReopenCause::User);
    owned.settle();
    let diagnostics = camera_diagnostics(owned.camera()).unwrap();
    assert_eq!(diagnostics.active, yuy2_configured().active);
    assert_eq!(diagnostics.requested_code, *b"YUY2");
    assert_eq!(diagnostics.last_buffer_code, None);
    let (_, second) = owned.next_built();
    deliver_to(&interface(second), S_OK, 0, Some(&yuy2_sample()));
    let diagnostics = camera_diagnostics(owned.camera()).unwrap();
    assert_eq!(diagnostics.last_buffer_code, Some(*b"YUY2"));
}

// --- a camera that needs the video processor: two builds per open --------------

fn scaled_mode() -> ScaledMode {
    ScaledMode {
        native: NativeType {
            subtype: Subtype::Nv12,
            size: size(640, 480),
            rate: (30, 1),
        },
        ask: size(1280, 960),
    }
}

/// A first build that finds no mode cropping to the output.
fn needs_scaling() -> Scripted {
    Scripted {
        result: Ok(Built::NeedsScaling(scaled_mode())),
        ..scripted()
    }
}

/// A second build that configured the reader with the video processor.
fn scaled_ready() -> Scripted {
    let configured = Configured {
        scaled: true,
        ..configured()
    };
    Scripted {
        result: Ok(Built::Ready(configured)),
        ..scripted()
    }
}

/// What an open answers.
type Opened = Result<(MediaFoundationCamera, Vec<FrameReceiver>), StageError>;

/// Opens "A" (listed alone) with `scripts`, the open bound `bound` and no
/// guard: the open's answer, the scripts and the steps.
fn try_open(scripts: Vec<Scripted>, bound: Duration) -> (Opened, Scripts, Arc<Seen>) {
    let (opened, scripts, seen, _steps) = try_open_watched(scripts, bound);
    (opened, scripts, seen)
}

/// As `try_open`, with every step the owner notes sent to the receiver.
fn try_open_watched(
    scripts: Vec<Scripted>,
    bound: Duration,
) -> (Opened, Scripts, Arc<Seen>, mpsc::Receiver<Step>) {
    let (trace, seen, steps) = watched(|_| {});
    let (seams, scripts) = scripted_seams(scripts, &["A"], FLUSH_BOUND);
    let start = OwnerStart {
        trace,
        seams,
        guard: None,
        ask: ask_nothing,
    };
    let device = DeviceId(String::from("A"));
    let opened = start_owner(ready(), &device, frame_request(), bound, start);
    (opened, scripts, seen, steps)
}

/// Waits until the owner notes `step`, at most `BOUND`.
fn wait_for(steps: &mpsc::Receiver<Step>, step: Step) {
    let deadline = Instant::now() + BOUND;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let noted = steps
            .recv_timeout(left)
            .expect("the owner did not get there");
        if noted == step {
            return;
        }
    }
}

impl Owned {
    fn scaled(&self) -> Vec<Option<ScaledMode>> {
        self.scripts.scaled.lock().unwrap().clone()
    }

    fn slot_empty(&self) -> Vec<bool> {
        self.scripts.slot_empty.lock().unwrap().clone()
    }
}

#[test]
fn scaled_open_lists_again_and_builds_once_more() {
    let mut first = needs_scaling();
    // Another device listed first: the look-up must take the exact link.
    first.then_list = Some(Ok(vec![String::from("B"), String::from("A")]));
    let owned = open_owned(vec![first, scaled_ready()], |_| {}, FLUSH_BOUND, false);
    assert_eq!(owned.builds(), 2);
    assert_eq!(owned.scaled(), [None, Some(scaled_mode())]);
    assert_eq!(owned.next_built().0, "A");
    assert_eq!(owned.next_built().0, "A");
    // The second listing began with nothing in the slot.
    assert_eq!(owned.slot_empty(), [true, true]);
    assert_eq!(owned.count(Step::LookUp), 1);
}

#[test]
fn native_open_builds_once_and_lists_once() {
    let owned = plain(1);
    assert_eq!(owned.builds(), 1);
    assert_eq!(owned.scaled(), [None]);
    assert_eq!(owned.slot_empty().len(), 1);
    assert_eq!(owned.count(Step::LookUp), 0);
}

#[test]
fn each_build_gets_its_own_session() {
    let owned = open_owned(
        vec![needs_scaling(), scaled_ready()],
        |_| {},
        FLUSH_BOUND,
        false,
    );
    let (_, first) = owned.next_built();
    let (_, second) = owned.next_built();
    assert!(!Arc::ptr_eq(&first.session, &second.session));
    assert_eq!(first.session.number(), second.session.number());
    assert!(first.session.stopped());
    assert!(!second.session.stopped());
}

#[test]
fn late_callback_of_the_first_build_touches_nothing() {
    let _mf = MediaFoundationForTest::start();
    let second = scaled_ready();
    let requests = Arc::clone(&second.requests);
    let mut owned = open_owned(vec![needs_scaling(), second], |_| {}, FLUSH_BOUND, false);
    let (_, first) = owned.next_built();
    let (_, second) = owned.next_built();
    assert_eq!(requests.load(SeqCst), 1);
    assert!(second.session.pending());
    let first = interface(first);
    deliver_to(&first, E_FAIL, has(MF_SOURCE_READERF_ERROR), None);
    deliver_to(&first, S_OK, 0, Some(&two_d_sample(WIDTH, HEIGHT)));
    assert_eq!(owned.camera().shared.lost_kind(), None);
    assert_eq!(owned.next().err(), Some(timeout()));
    assert_eq!(requests.load(SeqCst), 1);
    assert!(second.session.pending());
}

#[test]
fn device_gone_between_the_builds_is_not_found() {
    // At the open: the answer is `NotFound`, and no second build is made.
    let mut first = needs_scaling();
    first.then_list = Some(Ok(vec![String::from("B")]));
    let (opened, scripts, _seen) = try_open(vec![first, scaled_ready()], BOUND);
    assert_eq!(opened.err(), Some(not_found()));
    assert_eq!(scripts.builds.load(SeqCst), 1);
    // At a reopen: the device is marked not listed, which the timeout hook
    // reports once the reopen's own error is taken. No listing check is
    // sent, so only the look-up between the builds can mark it.
    let mut second = needs_scaling();
    second.then_list = Some(Ok(Vec::new()));
    let mut owned = open_owned(vec![scripted(), second], |_| {}, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    assert_eq!(owned.next_error_but_timeout(), Some(not_found()));
    assert_eq!(owned.next().err(), Some(not_found()));
    assert_eq!(owned.builds(), 2);
}

#[test]
fn second_build_asking_again_is_format_not_offered() {
    let (opened, scripts, _seen) = try_open(vec![needs_scaling(), needs_scaling()], BOUND);
    assert_eq!(opened.err(), Some(not_offered()));
    assert_eq!(scripts.builds.load(SeqCst), 2);
}

#[test]
fn close_during_the_second_build_builds_nothing() {
    let mut first = needs_scaling();
    first.close_after = true;
    let (opened, scripts, seen) = try_open(vec![first, scaled_ready()], BOUND);
    assert_eq!(opened.err(), Some(other()));
    assert_eq!(scripts.builds.load(SeqCst), 1);
    assert_eq!(count(&steps(&seen), Step::LookUp), 0);
}

#[test]
fn listing_failing_between_the_builds_is_its_error() {
    let mut first = needs_scaling();
    first.then_list = Some(Err(()));
    let (opened, scripts, seen) = try_open(vec![first, scaled_ready()], BOUND);
    // The scripted listing fails with `Other`.
    assert_eq!(opened.err(), Some(other()));
    assert_eq!(scripts.builds.load(SeqCst), 1);
    assert_eq!(count(&steps(&seen), Step::LookUp), 1);
}

/// The open's bound passes while the first build is held: the open answers
/// `Other`, and once the build is let go the owner reads the drop's flag
/// between the builds and makes no second one.
#[test]
fn open_bound_passing_during_the_first_build_makes_no_second_build() {
    let (go, stall) = mpsc::channel();
    let mut first = needs_scaling();
    first.stall = Some(stall);
    let bound = Duration::from_millis(1);
    let (opened, scripts, seen, noted) = try_open_watched(vec![first, scaled_ready()], bound);
    assert_eq!(opened.err(), Some(other()));
    go.send(()).unwrap();
    wait_for(&noted, Step::ReleaseGuard);
    assert_eq!(scripts.builds.load(SeqCst), 1);
    assert_eq!(count(&steps(&seen), Step::LookUp), 0);
}

/// The owner shuts the first build's source and activation down before it
/// lists again, and the close finds nothing left to shut down.
#[test]
fn scaled_open_shuts_the_first_build_down_before_the_second_listing() {
    let mut first = needs_scaling();
    first.activation = true;
    let mut owned = open_owned(vec![first, scaled_ready()], |_| {}, FLUSH_BOUND, false);
    let noted = steps(&owned.seen);
    let shut = noted
        .iter()
        .position(|step| *step == Step::ShutDownActivation);
    let look_up = noted.iter().position(|step| *step == Step::LookUp);
    assert!(shut.is_some() && shut < look_up, "{noted:?}");
    owned.drop_camera();
    owned.wait_step(Step::ReleaseGuard);
    assert_eq!(owned.count(Step::ShutDownActivation), 1);
}

#[test]
fn reopen_of_a_scaled_camera_builds_twice_again() {
    let sessions = vec![
        needs_scaling(),
        scaled_ready(),
        needs_scaling(),
        scaled_ready(),
    ];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 4);
    let mode = Some(scaled_mode());
    assert_eq!(owned.scaled(), [None, mode, None, mode]);
    assert_eq!(owned.count(Step::LookUp), 3);
}

#[test]
fn scaled_reopen_after_fallback_looks_up_the_fallen_back_link() {
    let sessions = vec![scripted(), needs_scaling(), scaled_ready()];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    owned.list(&["B"]);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
    let links: Vec<String> = (0..3).map(|_| owned.next_built().0).collect();
    assert_eq!(links, ["A", "B", "B"]);
    assert_eq!(owned.scaled(), [None, None, Some(scaled_mode())]);
}

#[test]
fn second_build_failing_in_a_reopen_releases_and_fails_once() {
    let mut third = scripted();
    third.result = Err(busy());
    third.put_on_error = true;
    let requests = Arc::clone(&third.requests);
    let sessions = vec![scripted(), needs_scaling(), third];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.builds(), 3);
    let after_look_up = after(&steps(&owned.seen), Step::LookUp);
    assert_eq!(after_look_up[..2], [Step::TakeReader, Step::ReleaseReader]);
    assert!(owned.camera().shared.reader.lock().unwrap().is_none());
    assert_eq!(requests.load(SeqCst), 0);
    assert_eq!(owned.next().err(), Some(busy()));
    assert_eq!(owned.next().err(), Some(timeout()));
}

#[test]
fn reopen_from_scaled_to_native_reads_plain_buffers_again() {
    let _mf = MediaFoundationForTest::start();
    let sessions = vec![needs_scaling(), scaled_ready(), scripted()];
    let mut owned = open_owned(sessions, |_| {}, FLUSH_BOUND, false);
    let _ = owned.next_built();
    let (_, scaled) = owned.next_built();
    // Under scaling a plain buffer is refused (the first sample: lost).
    deliver_to(&interface(scaled), S_OK, 0, Some(&nv12_sample()));
    assert_eq!(owned.next().err(), Some(not_offered()));
    owned.ask(ReopenCause::User);
    owned.settle();
    assert_eq!(owned.next().err(), Some(timeout()));
    let (_, native) = owned.next_built();
    deliver_to(&interface(native), S_OK, 0, Some(&nv12_sample()));
    assert!(owned.next().is_ok());
}
