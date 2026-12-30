// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows reopen policy through the host's real loop: `ProcessCapture`
//! over the shared fake backend, whose policies this module makes as
//! `WindowsPolicy`, with the fake's scripted children and a clock the test
//! moves. The host tells the policy of a loss before its error is
//! published and of an act or an answer after theirs; these sequences pin
//! what that gives the receivers and the hook.
//!
//! The policy is wrapped in a recorder (the shared fake's `PolicyBook`
//! records only its own policy). Every wait is on a recorded call, a
//! frame or a process's state; no sleep. A test that would hang on a wrong
//! implementation says so; nextest's timeout is then the oracle, as in the
//! host's own tests. Every test joins the children's threads it made.

use std::num::{NonZeroU8, NonZeroU32};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use super::super::backend::READY_BOUND;
use super::super::policy::WindowsPolicy;
use crate::capture::{
    Capture, CaptureRequest, Device, DeviceId, END_FINAL_BOUND, EndState, Ends, Haste, ReopenCause,
    Reopener, WhenGone,
};
use crate::convert::Layout;
use crate::fake::FakePicture;
use crate::handoff::{Counts, FrameReceiver, TimeoutHook};
use crate::process::fake::{Call, FakeBackend, FakeClock, FakeListing, FakeSystem, Script};
use crate::process::host::{ProcessCamera, ProcessCapture};
use crate::process::policy::{Answer, Asked, DeviceRule, ReopenPolicy};
use crate::process::records::ChildState;
use crate::process::seams::{Clock, Exited};

const LONG: Duration = Duration::from_secs(3600);
const WARM_UP: Duration = Duration::from_secs(4);

fn size() -> FrameSize {
    FrameSize::new(4, 2).unwrap()
}

fn kind(error: StageError) -> CaptureErrorKind {
    match error.stage {
        garim_core::Stage::Capture(kind) => kind,
        _ => CaptureErrorKind::Other,
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the wrapped policies were told, and what their requests answered.
#[derive(Default)]
struct Book {
    calls: Mutex<(Vec<Call>, Vec<Asked>)>,
    changed: Condvar,
    /// The publisher's counts, kept from `attach`.
    counts: std::sync::OnceLock<Counts>,
}

impl Book {
    fn note(&self, call: Call, asked: Option<Asked>) {
        let mut calls = lock(&self.calls);
        calls.0.push(call);
        calls.1.extend(asked);
        self.changed.notify_all();
    }

    fn count(&self, call: &Call) -> usize {
        lock(&self.calls).0.iter().filter(|c| *c == call).count()
    }

    fn calls(&self) -> Vec<Call> {
        lock(&self.calls).0.clone()
    }

    fn last_asked(&self) -> Option<Asked> {
        lock(&self.calls).1.last().copied()
    }

    fn wait_count(&self, call: &Call, count: usize) {
        let calls = lock(&self.calls);
        let _calls = self
            .changed
            .wait_while(calls, |c| c.0.iter().filter(|x| *x == call).count() < count)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// `WindowsPolicy`, every call noted in a [`Book`] before it returns.
struct Recorded {
    inner: WindowsPolicy,
    book: Arc<Book>,
}

impl ReopenPolicy for Recorded {
    fn attach(&mut self, counts: Counts) {
        let _ = self.book.counts.set(counts.clone());
        self.inner.attach(counts);
        self.book.note(Call::Attach, None);
    }

    fn request(&mut self, cause: ReopenCause, now: CaptureTime) -> Asked {
        let asked = self.inner.request(cause, now);
        self.book.note(Call::Request(cause), Some(asked));
        asked
    }

    fn state(&mut self, what: ChildState, now: CaptureTime) -> Asked {
        let asked = self.inner.state(what, now);
        self.book.note(Call::State(what), Some(asked));
        asked
    }

    fn wants_reopen(&self) -> bool {
        self.inner.wants_reopen()
    }

    fn device_rule(&mut self) -> DeviceRule {
        let rule = self.inner.device_rule();
        self.book.note(Call::DeviceRule(rule.look_up), None);
        rule
    }

    fn reopened(&mut self, device: &DeviceId, now: CaptureTime) {
        self.inner.reopened(device, now);
        self.book.note(Call::Reopened(device.clone()), None);
    }

    fn answered(&mut self, answer: Answer, now: CaptureTime) {
        self.inner.answered(answer, now);
        self.book.note(Call::Answered(answer), None);
    }

    fn withdrawn(&mut self, now: CaptureTime) {
        self.inner.withdrawn(now);
        self.book.note(Call::Withdrawn, None);
    }

    fn acted(&mut self, now: CaptureTime) {
        self.inner.acted(now);
        self.book.note(Call::Acted, None);
    }

    fn lost(&mut self, kind: CaptureErrorKind, now: CaptureTime) {
        self.inner.lost(kind, now);
        self.book.note(Call::Lost(kind), None);
    }

    fn timeout_hook(&mut self, clock: Clock) -> TimeoutHook {
        self.inner.timeout_hook(clock)
    }

    fn wants_listing_check(&self, now: CaptureTime) -> bool {
        self.inner.wants_listing_check(now)
    }

    fn listing_checked(&mut self, listed: &Result<Vec<Device>, StageError>, now: CaptureTime) {
        self.inner.listing_checked(listed, now);
        self.book.note(Call::ListingChecked, None);
    }

    fn known_gone(&self) -> bool {
        self.inner.known_gone()
    }

    fn reopening(&self, now: CaptureTime) -> bool {
        self.inner.reopening(now)
    }

    fn closing(&mut self) {
        self.inner.closing();
        self.book.note(Call::Closing, None);
    }
}

type Camera = ProcessCamera<FakeBackend>;

/// A capture over the fake backend making `WindowsPolicy`s, a fake
/// listing and a hand-moved clock.
struct Rig {
    clock: FakeClock,
    backend: FakeBackend,
    listing: FakeListing,
    capture: ProcessCapture<FakeBackend, FakeListing>,
    book: Arc<Book>,
}

impl Rig {
    fn new() -> Rig {
        let clock = FakeClock::new(Duration::from_secs(100));
        let book = Arc::new(Book::default());
        let noting = Arc::clone(&book);
        let backend = FakeBackend::with_policies(
            &clock,
            64,
            Box::new(move |device, when_gone| {
                Box::new(Recorded {
                    inner: WindowsPolicy::new(device, when_gone),
                    book: Arc::clone(&noting),
                })
            }),
        );
        let listing = FakeListing::new();
        let capture = ProcessCapture::new(
            backend.clone(),
            listing.clone(),
            clock.as_clock(),
            READY_BOUND,
        );
        Rig {
            clock,
            backend,
            listing,
            capture,
            book,
        }
    }

    fn open(&self, when_gone: WhenGone) -> (Camera, Vec<FrameReceiver>, Reopener) {
        let request = CaptureRequest {
            output_size: size(),
            fps: NonZeroU32::MIN,
            consumers: NonZeroU8::MIN,
            when_gone,
        };
        let (camera, receivers) = self.capture.open(&FakeSystem::device(), request).unwrap();
        let reopener = self.capture.reopener(&camera).unwrap();
        (camera, receivers, reopener)
    }

    /// Child `n` captures a marker picture now.
    fn deliver(&self, n: usize) {
        let picture = FakePicture::marker(Layout::Bgra, size());
        self.backend
            .child(n)
            .system
            .deliver(&picture.picture(), self.clock.now());
    }

    /// Drives the reader thread one turn at a time until `done`, by state
    /// records of child `n`: each wakes the thread's wait, and the thread
    /// makes the policy's listing check at the start of its next turn
    /// (`reader.rs`, `turn`). The record changes neither the clock nor the
    /// publisher's counts (`WindowsPolicy::state` answers `Nothing`), so a
    /// warm-up is left as it was. Each record is waited for as the policy
    /// took it; no step limit (the test's timeout is the oracle).
    fn turn_until(&self, n: usize, done: impl Fn() -> bool) {
        let child = self.backend.child(n);
        let stalled = Call::State(ChildState::DeliveringStalled);
        let mut sent = self.book.count(&stalled);
        while !done() {
            child
                .states()
                .expect("the child lives")
                .report(ChildState::DeliveringStalled);
            sent += 1;
            self.book.wait_count(&stalled, sent);
        }
    }

    /// Waits until the publisher has handed over `n` frames in all: the
    /// count moves after the hand-over, so a receiver can hold a frame the
    /// count does not show yet. No step limit (the test's timeout is the
    /// oracle).
    fn wait_published(&self, n: u64) {
        while self
            .book
            .counts
            .get()
            .is_none_or(|counts| counts.now().0 < n)
        {
            thread::yield_now();
        }
    }

    /// Ends `camera` in haste, waits for `Ended`, and joins every child.
    fn finish(&self, camera: Camera) {
        let start = Instant::now();
        let mut ending = Box::new(camera).end(Haste::Leaving, start);
        for child in self.backend.children() {
            child.release();
        }
        loop {
            match ending.state(start) {
                EndState::Ending => thread::yield_now(),
                other => {
                    assert!(matches!(other, EndState::Ended(_)));
                    break;
                }
            }
        }
        self.backend.join_children();
    }
}

fn next(receivers: &mut [FrameReceiver]) -> Result<(), StageError> {
    receivers[0].next_frame(LONG).map(|_| ())
}

/// What a silent receiver is told now (the policy's hook, or an error
/// still in the mailbox).
fn silence(receivers: &mut [FrameReceiver]) -> CaptureErrorKind {
    kind(receivers[0].next_frame(Duration::ZERO).unwrap_err())
}

#[test]
fn a_child_that_fails_mid_stream_is_told_to_silent_waits_until_the_next_act() {
    let rig = Rig::new();
    let (camera, mut receivers, reopener) = rig.open(WhenGone::NotFound);
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Busy));
    assert_eq!(
        next(&mut receivers).map_err(kind),
        Err(CaptureErrorKind::Busy)
    );
    // No wait for the policy's `lost` here: the host tells the policy of
    // the loss before it publishes the error, so once the receiver has the
    // error, the hook already answers with its kind; every silent wait
    // after it is told so, until the next act.
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Busy);
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Busy);
    reopener.ask.as_ref()(ReopenCause::User);
    rig.book.wait_count(&Call::Answered(Answer::Opened), 1);
    // The act cleared it: a plain timeout from now on.
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    assert_eq!(silence(&mut receivers), CaptureErrorKind::Timeout);
    rig.finish(camera);
}

#[test]
fn a_users_request_after_a_failure_acts_and_the_warm_up_counts_from_opened() {
    let rig = Rig::new();
    let (camera, mut receivers, reopener) = rig.open(WhenGone::NotFound);
    rig.backend
        .child(0)
        .system
        .fail(StageError::capture(CaptureErrorKind::Other));
    assert!(next(&mut receivers).is_err());
    rig.book.wait_count(&Call::Lost(CaptureErrorKind::Other), 1);
    reopener.ask.as_ref()(ReopenCause::User);
    rig.book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert!(rig.backend.child(0).process.has_exited());
    assert_eq!(rig.backend.starts(), 2);
    // The baseline is the counts at `Opened`, the act's `Timeout` in them:
    // with no frame since, the warm-up holds until four seconds pass.
    assert!(reopener.reopening.as_ref()());
    rig.clock.advance(WARM_UP - Duration::from_millis(1));
    assert!(reopener.reopening.as_ref()());
    rig.clock.advance(Duration::from_millis(1));
    assert!(!reopener.reopening.as_ref()());
    // A second reopen: a frame of the new child ends its warm-up.
    reopener.ask.as_ref()(ReopenCause::User);
    rig.book.wait_count(&Call::Answered(Answer::Opened), 2);
    assert!(reopener.reopening.as_ref()());
    rig.deliver(2);
    while next(&mut receivers).is_err() {}
    // The count moves after the hand-over: the warm-up reads it.
    rig.wait_published(1);
    assert!(!reopener.reopening.as_ref()());
    rig.finish(camera);
}

#[test]
fn a_request_while_frames_arrive_does_nothing_and_ends_no_child() {
    let rig = Rig::new();
    let (camera, mut receivers, reopener) = rig.open(WhenGone::NotFound);
    rig.deliver(0);
    assert!(next(&mut receivers).is_ok());
    // The count moves after the hand-over: the request reads it.
    rig.wait_published(1);
    // The request is judged as it is asked, under the host's lock.
    reopener.ask.as_ref()(ReopenCause::User);
    assert_eq!(rig.book.last_asked(), Some(Asked::Nothing));
    assert_eq!(rig.book.count(&Call::Acted), 0);
    assert!(!reopener.reopening.as_ref()());
    assert!(!rig.backend.child(0).process.has_exited());
    assert_eq!(rig.backend.starts(), 1);
    rig.finish(camera);
}

#[test]
fn a_device_gone_at_the_look_up_is_not_found_and_a_users_request_opens_the_first_listed() {
    let rig = Rig::new();
    let (camera, mut receivers, reopener) = rig.open(WhenGone::OpenDefault);
    rig.listing.set(Ok(Vec::new()));
    reopener.ask.as_ref()(ReopenCause::Device);
    rig.book.wait_count(&Call::Answered(Answer::NoDevice), 1);
    assert_eq!(
        next(&mut receivers).map_err(kind),
        Err(CaptureErrorKind::NotFound)
    );
    assert_eq!(silence(&mut receivers), CaptureErrorKind::NotFound);
    assert_eq!(rig.backend.starts(), 1);
    let other = DeviceId(String::from("another"));
    rig.listing.set(Ok(vec![Device {
        id: other.clone(),
        name: String::from("another"),
    }]));
    reopener.ask.as_ref()(ReopenCause::User);
    assert_eq!(rig.book.last_asked(), Some(Asked::Act));
    rig.book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert!(rig.book.calls().contains(&Call::Reopened(other.clone())));
    assert_eq!(rig.backend.child(1).system.opened_device(), Some(other));
    rig.finish(camera);
}

#[test]
fn an_old_child_that_does_not_end_holds_requests_until_it_exits() {
    let rig = Rig::new();
    rig.backend.script([Script::Ignores]);
    let (camera, _receivers, reopener) = rig.open(WhenGone::NotFound);
    reopener.ask.as_ref()(ReopenCause::User);
    rig.book.wait_count(&Call::Acted, 1);
    let child = rig.backend.child(0);
    while child.process.waiters() == 0 {
        thread::yield_now();
    }
    rig.clock.advance(END_FINAL_BOUND);
    rig.book
        .wait_count(&Call::Answered(Answer::OldChildNotEnded), 1);
    reopener.ask.as_ref()(ReopenCause::User);
    assert_eq!(rig.book.last_asked(), Some(Asked::Nothing));
    assert!(!reopener.reopening.as_ref()());
    assert_eq!(rig.backend.starts(), 1);
    child.release();
    rig.book.wait_count(&Call::Withdrawn, 1);
    reopener.ask.as_ref()(ReopenCause::User);
    assert_eq!(rig.book.last_asked(), Some(Asked::Act));
    rig.book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert_eq!(rig.backend.starts(), 2);
    rig.finish(camera);
}

#[test]
fn a_listing_check_the_hook_asks_finds_the_device_gone_and_a_request_acts_inside_the_warm_up() {
    let rig = Rig::new();
    let (camera, mut receivers, reopener) = rig.open(WhenGone::NotFound);
    reopener.ask.as_ref()(ReopenCause::User);
    rig.book.wait_count(&Call::Answered(Answer::Opened), 1);
    assert!(reopener.reopening.as_ref()());
    // Inside the warm-up, with the device listed, a request does nothing.
    reopener.ask.as_ref()(ReopenCause::User);
    assert_eq!(rig.book.last_asked(), Some(Asked::Nothing));
    rig.listing.set(Ok(Vec::new()));
    // The first silent wait takes the act's `Timeout` from the mailbox; the
    // second reaches the hook, which asks for a look (at most once a
    // second); the reader thread makes it at a turn of its own.
    let _ = silence(&mut receivers);
    let _ = silence(&mut receivers);
    rig.turn_until(1, || rig.book.count(&Call::ListingChecked) == 1);
    // The hook now says `NotFound`; the warm-up still holds, and the
    // device gone makes the next request act inside it.
    assert_eq!(silence(&mut receivers), CaptureErrorKind::NotFound);
    assert!(reopener.reopening.as_ref()());
    reopener.ask.as_ref()(ReopenCause::User);
    assert_eq!(rig.book.last_asked(), Some(Asked::Act));
    rig.book.wait_count(&Call::Answered(Answer::NoDevice), 1);
    rig.finish(camera);
}
