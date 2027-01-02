// SPDX-License-Identifier: GPL-3.0-or-later
//! In-memory fakes of the capture process's seams, for the neutral half's
//! tests (test-only feature `fake`): a region of words, channels over a
//! bounded byte queue, a condvar wake, a frame signal, a process whose
//! `exit` ends only the calling thread, and a camera system the test
//! drives. They allocate freely and read no clock; nothing here is on a
//! shipped build's path.
//!
//! A fake process's `exit` records its first code, runs the hooks given
//! to [`FakeProcess::on_exit`], and unwinds a private marker that the top
//! of a thread made by [`FakeProcess::spawn`] catches, so a test sees the
//! code a real process would have exited with and its threads end. The
//! child's channel thread is not made by `spawn` (the child starts it);
//! its end shows as its receiver and wake being dropped
//! ([`Probe::wait_reader_gone`]).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureTime, StageError};

use super::seams::{
    Clock, Exited, Notify, PeerGone, Put, Receiver, Region, Sender, Wake, Waker, Woke,
};

use super::child::{ChildSide, Ender, Logger, StateSink, run_until};
use super::policy::{Answer, Asked, DeviceRule, LookUp, ReopenPolicy};
use super::records::ChildState;
use super::ring::words_for;
use super::seams::{Backend, StartError, Started};
use crate::capture::{
    Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Ending, Ends, Haste, ReopenCause,
    WhenGone,
};
use crate::convert::SourcePicture;
use crate::handoff::{Counts, FrameReceiver, Publisher, TimeoutHook, hand_off};
use garim_core::FrameSize;
use std::sync::OnceLock;
use std::sync::atomic::AtomicU8;

/// Something whose waits are bounded by a [`FakeClock`]: it is woken to
/// look again whenever the clock moves.
trait Tick: Send + Sync {
    fn tick(&self);
}

/// A capture clock the test moves by hand. The fakes' timed waits on it
/// block until their event or until the test has moved the clock past
/// their deadline, so a timeout happens exactly when the test says and
/// nothing sleeps. A clone is the same clock.
#[derive(Clone)]
pub(crate) struct FakeClock(Arc<ClockInner>);

struct ClockInner {
    now: Mutex<Duration>,
    waiters: Mutex<Vec<Weak<dyn Tick>>>,
    /// Run after each read through the host's seam, which then also moves
    /// the clock 1 ms: a test's way into the moment the host reads it.
    on_read: Mutex<Option<ReadHook>>,
}

/// A hook a [`FakeClock`] runs on each read through its host's seam.
pub(crate) type ReadHook = Arc<dyn Fn() + Send + Sync>;

impl FakeClock {
    /// A clock that reads `start`.
    pub(crate) fn new(start: Duration) -> FakeClock {
        FakeClock(Arc::new(ClockInner {
            now: Mutex::new(start),
            waiters: Mutex::default(),
            on_read: Mutex::default(),
        }))
    }

    /// What it reads now.
    pub(crate) fn now(&self) -> CaptureTime {
        CaptureTime::from_duration(*self.0.now.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Moves it forward by `by` and wakes every wait bounded by it.
    pub(crate) fn advance(&self, by: Duration) {
        {
            let mut now = self.0.now.lock().unwrap_or_else(PoisonError::into_inner);
            *now = now.saturating_add(by);
        }
        // Taken out first: a tick takes its waiter's own lock, never the
        // clock's.
        let waiters: Vec<_> = {
            let mut waiters = self
                .0
                .waiters
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            waiters.retain(|waiter| waiter.strong_count() > 0);
            waiters.iter().filter_map(Weak::upgrade).collect()
        };
        for waiter in waiters {
            waiter.tick();
        }
    }

    /// The host's clock seam reading this clock.
    pub(crate) fn as_clock(&self) -> Clock {
        let clock = self.clone();
        Arc::new(move || clock.read())
    }

    /// From now on each read through the host's seam moves the clock 1 ms
    /// after it is read and then runs `hook`, with no lock held.
    pub(crate) fn tick_on_read(&self, hook: ReadHook) {
        *self
            .0
            .on_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(hook);
    }

    /// A read through the host's seam.
    fn read(&self) -> CaptureTime {
        let now = self.now();
        let hook = self
            .0
            .on_read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(hook) = hook {
            self.advance(Duration::from_millis(1));
            hook();
        }
        now
    }

    /// The moment `timeout` from now.
    fn deadline(&self, timeout: Duration) -> CaptureTime {
        CaptureTime::from_duration(self.now().as_duration().saturating_add(timeout))
    }

    fn passed(&self, deadline: CaptureTime) -> bool {
        self.now() >= deadline
    }

    fn register(&self, waiter: Weak<dyn Tick>) {
        self.0
            .waiters
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(waiter);
    }
}

/// A zero-filled region of words.
pub(crate) struct FakeRegion(Vec<AtomicU64>);

impl FakeRegion {
    /// `len` zero words.
    pub(crate) fn new(len: usize) -> FakeRegion {
        FakeRegion((0..len).map(|_| AtomicU64::new(0)).collect())
    }
}

impl Region for FakeRegion {
    fn words(&self) -> &[AtomicU64] {
        &self.0
    }
}

/// One direction of a channel: its queue, and the state of the wake that
/// watches it.
struct Pipe {
    state: Mutex<PipeState>,
    changed: Condvar,
}

struct PipeState {
    bytes: VecDeque<u8>,
    capacity: usize,
    sender_gone: bool,
    receiver_gone: bool,
    wake_gone: bool,
    asked: bool,
    frame: bool,
    waits: u64,
    /// Waits that returned an event (not a timeout): the wakes given.
    given: u64,
    /// The wake reports a frame signal before waiting records, as a
    /// backend whose frame event is looked at first would.
    frame_first: bool,
    /// A `put` waits until released.
    puts_held: bool,
    /// `put`s entered.
    puts: u64,
}

impl Pipe {
    fn lock(&self) -> MutexGuard<'_, PipeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the state under the lock and wakes every waiter.
    fn change(&self, change: impl FnOnce(&mut PipeState)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }
}

impl Tick for Pipe {
    fn tick(&self) {
        self.change(|_| {});
    }
}

/// A channel's direction of at most `capacity` bytes in flight: its
/// sending half, its reading half, the wake over the reading half, and
/// the frame signal that wake sees. The wake's timeouts are real time.
pub(crate) fn pipe(capacity: usize) -> (FakeSender, FakeReceiver, FakeWake, FakeNotify) {
    pipe_on(capacity, None)
}

/// As [`pipe`], with the wake's timeouts on `clock` when one is given.
pub(crate) fn pipe_on(
    capacity: usize,
    clock: Option<&FakeClock>,
) -> (FakeSender, FakeReceiver, FakeWake, FakeNotify) {
    let pipe = Arc::new(Pipe {
        state: Mutex::new(PipeState {
            bytes: VecDeque::new(),
            capacity,
            sender_gone: false,
            receiver_gone: false,
            wake_gone: false,
            asked: false,
            frame: false,
            waits: 0,
            given: 0,
            frame_first: false,
            puts_held: false,
            puts: 0,
        }),
        changed: Condvar::new(),
    });
    if let Some(clock) = clock {
        let ticked: Arc<dyn Tick> = pipe.clone();
        clock.register(Arc::downgrade(&ticked));
    }
    (
        FakeSender(Arc::clone(&pipe)),
        FakeReceiver(Arc::clone(&pipe)),
        FakeWake {
            pipe: Arc::clone(&pipe),
            on_entry: None,
            clock: clock.cloned(),
            panics_on_waker: false,
        },
        FakeNotify(pipe),
    )
}

/// The sending half; dropping it is the channel's end for the reader.
pub(crate) struct FakeSender(Arc<Pipe>);

impl Sender for FakeSender {
    fn put(&mut self, record: &[u8]) -> Put {
        let mut state = self.0.lock();
        state.puts += 1;
        self.0.changed.notify_all();
        let mut state = self
            .0
            .changed
            .wait_while(state, |s| s.puts_held)
            .unwrap_or_else(PoisonError::into_inner);
        if state.receiver_gone {
            return Put::PeerGone;
        }
        if state.bytes.len() + record.len() > state.capacity {
            return Put::Full;
        }
        state.bytes.extend(record);
        drop(state);
        self.0.changed.notify_all();
        Put::Done
    }
}

impl Drop for FakeSender {
    fn drop(&mut self) {
        self.0.change(|state| state.sender_gone = true);
    }
}

/// The reading half.
pub(crate) struct FakeReceiver(Arc<Pipe>);

impl FakeReceiver {
    /// A handle that watches this direction from the test.
    pub(crate) fn probe(&self) -> Probe {
        Probe(Arc::clone(&self.0))
    }
}

impl Receiver for FakeReceiver {
    fn take(&mut self, into: &mut [u8]) -> Result<usize, PeerGone> {
        let mut state = self.0.lock();
        if state.bytes.is_empty() {
            return if state.sender_gone {
                Err(PeerGone)
            } else {
                Ok(0)
            };
        }
        let taken = into.len().min(state.bytes.len());
        for (to, byte) in into.iter_mut().zip(state.bytes.drain(..taken)) {
            *to = byte;
        }
        Ok(taken)
    }
}

impl Drop for FakeReceiver {
    fn drop(&mut self) {
        self.0.change(|state| state.receiver_gone = true);
    }
}

/// A test's view of one direction.
pub(crate) struct Probe(Arc<Pipe>);

impl Probe {
    /// Whether an ask is pending.
    pub(crate) fn asked(&self) -> bool {
        self.0.lock().asked
    }

    /// Holds every later `put` on this direction until
    /// [`Probe::release_puts`].
    pub(crate) fn hold_puts(&self) {
        self.0.lock().puts_held = true;
    }

    /// Lets held and later `put`s go on.
    pub(crate) fn release_puts(&self) {
        self.0.change(|state| state.puts_held = false);
    }

    /// Waits until `count` `put`s were entered on this direction.
    pub(crate) fn wait_puts(&self, count: u64) {
        let state = self.0.lock();
        drop(
            self.0
                .changed
                .wait_while(state, |s| s.puts < count)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// The wakes this direction's wake has given (waits that returned an
    /// event rather than a timeout).
    pub(crate) fn given(&self) -> u64 {
        self.0.lock().given
    }

    /// Waits until this direction's wake has entered `count` waits.
    pub(crate) fn wait_waits(&self, count: u64) {
        let state = self.0.lock();
        drop(
            self.0
                .changed
                .wait_while(state, |s| s.waits < count)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Waits until the reading half and its wake are both dropped: the
    /// thread that read this direction has ended. Never returns when it
    /// does not end (the test's timeout is the oracle).
    pub(crate) fn wait_reader_gone(&self) {
        let state = self.0.lock();
        let _gone = self
            .0
            .changed
            .wait_while(state, |s| !(s.receiver_gone && s.wake_gone))
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// A hook run at the entry of each [`FakeWake::wait`], before it blocks.
pub(crate) type EntryHook = Box<dyn FnMut() + Send>;

/// The wake over one direction; its ask is sticky.
pub(crate) struct FakeWake {
    pipe: Arc<Pipe>,
    on_entry: Option<EntryHook>,
    /// Where its timeouts are counted; real time when `None`.
    clock: Option<FakeClock>,
    /// `waker` panics: the host's seam between a start's return and its
    /// recording.
    panics_on_waker: bool,
}

impl FakeWake {
    /// Runs `hook` at the entry of every later wait, before it blocks.
    pub(crate) fn on_entry(&mut self, hook: EntryHook) {
        self.on_entry = Some(hook);
    }

    /// The waits entered so far.
    pub(crate) fn waits(&self) -> u64 {
        self.pipe.lock().waits
    }

    /// From now on a frame signal is reported before waiting records.
    pub(crate) fn frames_first(&mut self) {
        self.pipe.lock().frame_first = true;
    }

    /// Makes `waker` panic, as scripted.
    pub(crate) fn panic_on_waker(&mut self) {
        self.panics_on_waker = true;
    }
}

impl Wake for FakeWake {
    fn wait(&mut self, timeout: Duration) -> Woke {
        if let Some(hook) = &mut self.on_entry {
            hook();
        }
        // The deadline is read before the wait is counted as entered: a
        // test that moves the clock once it sees the wait entered must
        // find the deadline already set.
        let deadline = self.clock.as_ref().map(|clock| clock.deadline(timeout));
        let mut state = self.pipe.lock();
        state.waits += 1;
        self.pipe.changed.notify_all();
        let ready = |s: &PipeState| s.asked || !s.bytes.is_empty() || s.frame || s.sender_gone;
        let mut state = match (&self.clock, deadline) {
            (Some(clock), Some(deadline)) => self
                .pipe
                .changed
                .wait_while(state, |s| !ready(s) && !clock.passed(deadline))
                .unwrap_or_else(PoisonError::into_inner),
            _ => {
                self.pipe
                    .changed
                    .wait_timeout_while(state, timeout, |s| !ready(s))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
        };
        let woke = if std::mem::take(&mut state.asked) {
            Woke::Asked
        } else if state.frame_first && std::mem::take(&mut state.frame) {
            Woke::Frame
        } else if !state.bytes.is_empty() {
            Woke::Record
        } else if std::mem::take(&mut state.frame) {
            Woke::Frame
        } else if state.sender_gone {
            Woke::PeerGone
        } else {
            Woke::TimedOut
        };
        if woke != Woke::TimedOut {
            state.given += 1;
        }
        woke
    }

    fn waker(&self) -> Arc<dyn Waker> {
        assert!(
            !self.panics_on_waker,
            "the fake wake's waker panics, as scripted"
        );
        Arc::new(FakeWaker(Arc::clone(&self.pipe)))
    }
}

impl Drop for FakeWake {
    fn drop(&mut self) {
        self.pipe.change(|state| {
            state.wake_gone = true;
            state.asked = false;
        });
    }
}

struct FakeWaker(Arc<Pipe>);

impl Waker for FakeWaker {
    fn ask(&self) {
        self.0.change(|state| {
            if !state.wake_gone {
                state.asked = true;
            }
        });
    }
}

/// The frame signal of one direction's wake.
#[derive(Clone)]
pub(crate) struct FakeNotify(Arc<Pipe>);

impl Notify for FakeNotify {
    fn frame(&mut self) {
        self.0.change(|state| state.frame = true);
    }
}

/// What a fake `exit` unwinds with; caught by [`FakeProcess::spawn`].
struct ExitMarker;

/// A hook run once, at a fake process's first `exit`.
pub(crate) type ExitHook = Box<dyn FnOnce() + Send>;

/// The code a fake process "exits" with when it is terminated.
pub(crate) const FAKE_TERMINATED: u8 = 137;

/// A process seen from both sides: the child's `exit`, the host's
/// [`Exited`]. A terminate ends it at once with [`FAKE_TERMINATED`]
/// (its threads then end as their channel and camera go), unless it was
/// made to ignore the ask and the terminate: then it lives, and its
/// `exit` waits, until [`FakeProcess::release`].
pub(crate) struct FakeProcess {
    state: Mutex<ProcessState>,
    exited: Condvar,
    terminated: AtomicU64,
    clock: Option<FakeClock>,
}

#[derive(Default)]
struct ProcessState {
    code: Option<u8>,
    on_exit: Vec<ExitHook>,
    /// It ignores the ask and the terminate until released.
    ignoring: bool,
    /// Threads inside [`Exited::wait`].
    waiters: u64,
}

impl Tick for FakeProcess {
    fn tick(&self) {
        drop(self.lock());
        self.exited.notify_all();
    }
}

impl FakeProcess {
    /// A process that has not exited; its waits are real time.
    pub(crate) fn new() -> Arc<FakeProcess> {
        FakeProcess::on(None)
    }

    /// As [`FakeProcess::new`], with its waits on `clock` when one is given.
    pub(crate) fn on(clock: Option<&FakeClock>) -> Arc<FakeProcess> {
        let process = Arc::new(FakeProcess {
            state: Mutex::default(),
            exited: Condvar::new(),
            terminated: AtomicU64::new(0),
            clock: clock.cloned(),
        });
        if let Some(clock) = clock {
            let ticked: Arc<dyn Tick> = process.clone();
            clock.register(Arc::downgrade(&ticked));
        }
        process
    }

    fn lock(&self) -> MutexGuard<'_, ProcessState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// From now on it ignores the ask and the terminate.
    pub(crate) fn ignore(&self) {
        self.lock().ignoring = true;
    }

    /// It stops ignoring: a waiting `exit` goes on, and a terminate made
    /// meanwhile ends it now.
    pub(crate) fn release(&self) {
        let terminated = {
            let mut state = self.lock();
            state.ignoring = false;
            self.terminated() > 0
        };
        self.exited.notify_all();
        if terminated {
            self.record(FAKE_TERMINATED);
        }
    }

    /// Runs `hook` at the first exit (at once when it has exited).
    pub(crate) fn on_exit(&self, hook: ExitHook) {
        let mut state = self.lock();
        if state.code.is_some() {
            drop(state);
            hook();
        } else {
            state.on_exit.push(hook);
        }
    }

    /// The child's `exit`: records the first code, runs the hooks, and
    /// ends the calling thread. While the process ignores, it waits first.
    pub(crate) fn exit(self: &Arc<FakeProcess>) -> Arc<dyn Fn(u8) -> ! + Send + Sync> {
        let process = Arc::clone(self);
        Arc::new(move |code| {
            let state = process.lock();
            drop(
                process
                    .exited
                    .wait_while(state, |s| s.ignoring)
                    .unwrap_or_else(PoisonError::into_inner),
            );
            process.record(code);
            resume_unwind(Box::new(ExitMarker))
        })
    }

    fn record(&self, code: u8) {
        let hooks = {
            let mut state = self.lock();
            if state.code.is_some() {
                return;
            }
            state.code = Some(code);
            std::mem::take(&mut state.on_exit)
        };
        for hook in hooks {
            hook();
        }
        self.exited.notify_all();
    }

    /// Runs `work` on a thread of this process whose top catches the
    /// marker of `exit`; any other panic goes on to the join.
    pub(crate) fn spawn(&self, work: impl FnOnce() + Send + 'static) -> JoinHandle<()> {
        std::thread::spawn(move || {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(work))
                && !payload.is::<ExitMarker>()
            {
                resume_unwind(payload);
            }
        })
    }

    /// The exit code, once it has exited; waits for it (the test's
    /// timeout is the oracle).
    pub(crate) fn wait_code(&self) -> u8 {
        let state = self.lock();
        let state = self
            .exited
            .wait_while(state, |s| s.code.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        state.code.unwrap_or(0)
    }

    /// Threads inside [`Exited::wait`] now.
    pub(crate) fn waiters(&self) -> u64 {
        self.lock().waiters
    }

    /// Whether a thread is inside [`Exited::wait`] now.
    pub(crate) fn is_waited(&self) -> bool {
        self.waiters() > 0
    }

    /// How many times [`Exited::terminate`] was called.
    pub(crate) fn terminated(&self) -> u64 {
        self.terminated.load(Ordering::SeqCst)
    }
}

impl Exited for FakeProcess {
    fn has_exited(&self) -> bool {
        self.lock().code.is_some()
    }

    fn wait(&self, timeout: Duration) -> bool {
        // As the wake's: the deadline is set before the wait is counted.
        let deadline = self.clock.as_ref().map(|clock| clock.deadline(timeout));
        let mut state = self.lock();
        state.waiters += 1;
        self.exited.notify_all();
        let mut state = match (&self.clock, deadline) {
            (Some(clock), Some(deadline)) => self
                .exited
                .wait_while(state, |s| s.code.is_none() && !clock.passed(deadline))
                .unwrap_or_else(PoisonError::into_inner),
            _ => {
                self.exited
                    .wait_timeout_while(state, timeout, |s| s.code.is_none())
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
        };
        state.waiters -= 1;
        state.code.is_some()
    }

    fn terminate(&self) {
        self.terminated.fetch_add(1, Ordering::SeqCst);
        if !self.lock().ignoring {
            self.record(FAKE_TERMINATED);
        }
    }
}

/// A camera system the test drives, for the child's camera thread: one
/// device, opens counted, an open that can wait for the test's release,
/// and the opened camera's publisher in the test's hands. A clone is the
/// same system.
#[derive(Clone)]
pub(crate) struct FakeSystem {
    shared: Arc<SystemShared>,
    open_error: Option<StageError>,
    gated: bool,
    panics: bool,
}

struct SystemShared {
    state: Mutex<SystemState>,
    changed: Condvar,
}

#[derive(Default)]
struct SystemState {
    opens: u64,
    device: Option<DeviceId>,
    released: bool,
    closed: bool,
    publisher: Option<Publisher>,
}

impl SystemShared {
    fn lock(&self) -> MutexGuard<'_, SystemState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl FakeSystem {
    /// A system whose device opens at once.
    pub(crate) fn new() -> FakeSystem {
        FakeSystem {
            shared: Arc::new(SystemShared {
                state: Mutex::default(),
                changed: Condvar::new(),
            }),
            open_error: None,
            gated: false,
            panics: false,
        }
    }

    /// The same system, whose `open` fails with `error` after it is counted.
    pub(crate) fn failing_open(self, error: StageError) -> FakeSystem {
        FakeSystem {
            open_error: Some(error),
            ..self
        }
    }

    /// The same system, whose `open` waits for [`FakeSystem::release`] or
    /// [`FakeSystem::close`].
    pub(crate) fn gated(self) -> FakeSystem {
        FakeSystem {
            gated: true,
            ..self
        }
    }

    /// The same system, whose `open` panics after it is counted.
    pub(crate) fn panicking_open(self) -> FakeSystem {
        FakeSystem {
            panics: true,
            ..self
        }
    }

    /// The one device's id.
    pub(crate) fn device() -> DeviceId {
        DeviceId(String::from("fake-process-camera"))
    }

    /// Calls of `open` so far.
    pub(crate) fn opens(&self) -> u64 {
        self.shared.lock().opens
    }

    /// The device the last `open` was asked for.
    pub(crate) fn opened_device(&self) -> Option<DeviceId> {
        self.shared.lock().device.clone()
    }

    /// Waits until `open` has been called `count` times.
    pub(crate) fn wait_opens(&self, count: u64) {
        let state = self.shared.lock();
        let _state = self
            .shared
            .changed
            .wait_while(state, |s| s.opens < count)
            .unwrap_or_else(PoisonError::into_inner);
    }

    /// Lets a waiting and every later `open` go on.
    pub(crate) fn release(&self) {
        self.shared.lock().released = true;
        self.shared.changed.notify_all();
    }

    /// The system goes away, as with its process: the open camera's
    /// receivers are closed, and an `open` waiting or later fails.
    pub(crate) fn close(&self) {
        let publisher = {
            let mut state = self.shared.lock();
            state.closed = true;
            state.publisher.take()
        };
        self.shared.changed.notify_all();
        drop(publisher);
    }

    /// The open camera publishes `picture`, captured at `time`; nothing
    /// when no camera is open.
    pub(crate) fn deliver(&self, picture: &SourcePicture<'_>, time: CaptureTime) {
        if let Some(publisher) = &mut self.shared.lock().publisher {
            publisher.publish(picture, time);
        }
    }

    /// The open camera reports `error` to its receivers.
    pub(crate) fn fail(&self, error: StageError) {
        if let Some(publisher) = &mut self.shared.lock().publisher {
            publisher.fail(error);
        }
    }
}

impl Capture for FakeSystem {
    type Camera = FakeSystemCamera;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Ok(vec![Device {
            id: FakeSystem::device(),
            name: String::from("Fake process camera"),
        }])
    }

    fn formats(&self, _device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        Ok(Vec::new())
    }

    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(FakeSystemCamera, Vec<FrameReceiver>), StageError> {
        let mut state = self.shared.lock();
        state.opens += 1;
        state.device = Some(device.clone());
        self.shared.changed.notify_all();
        if self.panics {
            drop(state);
            panic!("the fake system's open panics, as scripted");
        }
        let mut state = self
            .shared
            .changed
            .wait_while(state, |s| self.gated && !s.released && !s.closed)
            .unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return Err(StageError::capture(CaptureErrorKind::Other));
        }
        if let Some(error) = self.open_error {
            return Err(error);
        }
        let (publisher, receivers) = hand_off(request.output_size, request.consumers, None)?;
        state.publisher = Some(publisher);
        Ok((FakeSystemCamera(Arc::clone(&self.shared)), receivers))
    }
}

/// A camera of [`FakeSystem`]; dropping it closes its receivers.
pub(crate) struct FakeSystemCamera(Arc<SystemShared>);

impl Drop for FakeSystemCamera {
    fn drop(&mut self) {
        let publisher = self.0.lock().publisher.take();
        drop(publisher);
    }
}

/// Holds no device: ended at once.
impl Ends for FakeSystemCamera {
    fn end(self: Box<Self>, haste: Haste, now: std::time::Instant) -> Box<dyn Ending> {
        drop(self);
        Box::new(()).end(haste, now)
    }
}

/// What one start of the [`FakeBackend`] does; a start with no script
/// left makes a child that opens.
#[derive(Clone, Debug)]
pub(crate) enum Script {
    /// A child that opens and streams what the test delivers.
    Opens,
    /// `start` fails.
    FailsStart,
    /// The child's camera never opens (it never sends `Opened`).
    NeverOpens,
    /// The child's camera fails to open with this error.
    FailsOpen(StageError),
    /// The child dies before its first record (its camera's open
    /// panics: it exits with 3 and sends nothing).
    DiesAtOnce,
    /// The child opens, then ignores the ask and the terminate until
    /// [`FakeChild::release`].
    Ignores,
    /// The host's channel to the child holds nothing: the first `put`
    /// is `Full`.
    FullChannel,
    /// The host's wake's `waker` panics: a panic between `start`'s
    /// return and the child's recording. The child ignores the terminate
    /// until released, so the gate is seen holding it.
    PanicsBeforeRecord,
}

/// One child the fake backend started, for the test to drive and join.
pub(crate) struct FakeChild {
    /// The child's process.
    pub(crate) process: Arc<FakeProcess>,
    /// Its camera system.
    pub(crate) system: FakeSystem,
    /// Its ring.
    pub(crate) region: Arc<FakeRegion>,
    /// Its frame signal to the host, for a test that writes the ring.
    pub(crate) notify: FakeNotify,
    /// What a backend's own threads in the child would hold, dropped when
    /// the child exits, as a process's exit closes its channel.
    handles: Arc<Mutex<Option<ChildHandles>>>,
    /// The host's side of its channel to the host: the host's waits.
    pub(crate) host: Probe,
    /// The host's channel to the child: the host's `put`s.
    pub(crate) to_child: Probe,
    probe: Probe,
    camera: Mutex<Option<JoinHandle<()>>>,
}

/// The child's ends a backend's own threads would hold.
struct ChildHandles {
    to_host: Arc<Mutex<FakeSender>>,
    states: StateSink,
    logger: Logger,
}

impl FakeChild {
    fn handles<T>(&self, take: impl FnOnce(&ChildHandles) -> T) -> Option<T> {
        lock(&self.handles).as_ref().map(take)
    }

    /// Where a backend's thread in the child reports states; `None` once
    /// the child has exited.
    pub(crate) fn states(&self) -> Option<StateSink> {
        self.handles(|h| h.states.clone())
    }

    /// Where a backend's thread in the child logs; `None` once the child
    /// has exited.
    pub(crate) fn logger(&self) -> Option<Logger> {
        self.handles(|h| h.logger.clone())
    }

    /// Sends `record` to the host on the child's channel, as the child's
    /// camera thread would; `PeerGone` once the child has exited.
    pub(crate) fn send(&self, record: &super::records::Record) -> Put {
        match self.handles(|h| Arc::clone(&h.to_host)) {
            Some(to_host) => lock(&to_host).put(&record.encode()),
            None => Put::PeerGone,
        }
    }

    /// Puts `bytes` on the child's channel to the host in one `put`, so
    /// the host finds them all at once; `PeerGone` once the child exited.
    pub(crate) fn send_burst(&self, bytes: &[u8]) -> Put {
        match self.handles(|h| Arc::clone(&h.to_host)) {
            Some(to_host) => lock(&to_host).put(bytes),
            None => Put::PeerGone,
        }
    }

    /// Lets a child that ignored the ask and the terminate go on.
    pub(crate) fn release(&self) {
        self.to_child.release_puts();
        self.process.release();
    }

    /// Waits for the child's two threads to end and joins its camera
    /// thread; never returns when they do not end (the test's timeout is
    /// the oracle).
    fn join(&self) {
        self.probe.wait_reader_gone();
        let camera = self
            .camera
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(camera) = camera {
            assert!(
                camera.join().is_ok(),
                "a fake child's camera thread panicked"
            );
        }
    }
}

/// A gate on the fake backend's `start`, for the window between a
/// reopen's reservation and its child's recording.
#[derive(Default)]
struct StartGate {
    state: Mutex<GateState>,
    changed: Condvar,
}

#[derive(Default)]
struct GateState {
    /// Starts block while it is set.
    held: bool,
    /// Calls of `start`, the blocked ones included.
    entered: u64,
    /// Pokes so far: each makes a held start ask its question once.
    pokes: u64,
}

/// A backend whose children are threads running the child's own loop
/// (`child::run_until`) over in-memory seams, with [`FakeSystem`] as
/// their camera. Its host-side waits are on the test's clock. A clone is
/// the same backend.
#[derive(Clone)]
pub(crate) struct FakeBackend(Arc<BackendState>);

struct BackendState {
    clock: FakeClock,
    scripts: Mutex<VecDeque<Script>>,
    children: Mutex<Vec<Arc<FakeChild>>>,
    /// Records the child's channel to the host holds.
    records_to_host: usize,
    gate: StartGate,
    book: Arc<PolicyBook>,
    /// A hook for the next child's host-side wake.
    next_entry: Mutex<Option<EntryHook>>,
    /// Every child's host-side wake reports frames before records.
    frames_first: AtomicBool,
    /// The next children's channels hold the host's `put`s.
    sends_held: AtomicBool,
    /// Makes the policies in place of [`FakePolicy`], when given.
    policies: Option<PolicyMaker>,
}

/// Makes a camera's reopen policy from the open's device and `WhenGone`.
pub(crate) type PolicyMaker =
    Box<dyn Fn(&DeviceId, WhenGone) -> Box<dyn ReopenPolicy> + Send + Sync>;

impl FakeBackend {
    /// A backend whose children's channels to the host hold
    /// `records_to_host` records, on `clock`.
    pub(crate) fn new(clock: &FakeClock, records_to_host: usize) -> FakeBackend {
        FakeBackend(Arc::new(BackendState {
            clock: clock.clone(),
            scripts: Mutex::default(),
            children: Mutex::default(),
            records_to_host,
            gate: StartGate::default(),
            book: Arc::default(),
            next_entry: Mutex::default(),
            frames_first: AtomicBool::new(false),
            sends_held: AtomicBool::new(false),
            policies: None,
        }))
    }

    /// The same as [`FakeBackend::new`], whose `policy` is made by
    /// `policies` in place of [`FakePolicy`] (whose [`PolicyBook`] then
    /// records nothing).
    #[cfg_attr(
        not(windows),
        expect(dead_code, reason = "only the Windows backend's policy tests use it")
    )]
    pub(crate) fn with_policies(
        clock: &FakeClock,
        records_to_host: usize,
        policies: PolicyMaker,
    ) -> FakeBackend {
        FakeBackend(Arc::new(BackendState {
            clock: clock.clone(),
            scripts: Mutex::default(),
            children: Mutex::default(),
            records_to_host,
            gate: StartGate::default(),
            book: Arc::default(),
            next_entry: Mutex::default(),
            frames_first: AtomicBool::new(false),
            sends_held: AtomicBool::new(false),
            policies: Some(policies),
        }))
    }

    /// The next child's host-side wake runs `hook` at the entry of each
    /// wait, before it blocks.
    pub(crate) fn on_next_wake_entry(&self, hook: EntryHook) {
        *lock(&self.0.next_entry) = Some(hook);
    }

    /// From now on a new child's channel holds the host's `put`s until
    /// its [`FakeChild::to_child`] releases them.
    pub(crate) fn hold_sends(&self) {
        self.0.sends_held.store(true, Ordering::SeqCst);
    }

    /// From now on every child's host-side wake reports a frame signal
    /// before waiting records.
    pub(crate) fn frames_before_records(&self) {
        self.0.frames_first.store(true, Ordering::SeqCst);
    }

    /// The next starts follow `scripts`, in order.
    pub(crate) fn script(&self, scripts: impl IntoIterator<Item = Script>) {
        lock(&self.0.scripts).extend(scripts);
    }

    /// What the policies this backend made recorded.
    pub(crate) fn book(&self) -> Arc<PolicyBook> {
        Arc::clone(&self.0.book)
    }

    /// The children started so far.
    pub(crate) fn children(&self) -> Vec<Arc<FakeChild>> {
        lock(&self.0.children).clone()
    }

    /// The `n`-th child started (from 0); waits until it exists.
    pub(crate) fn child(&self, n: usize) -> Arc<FakeChild> {
        loop {
            if let Some(child) = lock(&self.0.children).get(n) {
                return Arc::clone(child);
            }
            let gate = lock(&self.0.gate.state);
            let _gate = self
                .0
                .gate
                .changed
                .wait_while(gate, |_| lock(&self.0.children).len() <= n)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Calls of `start` so far, the blocked ones included.
    pub(crate) fn starts(&self) -> u64 {
        lock(&self.0.gate.state).entered
    }

    /// From now on `start` blocks until [`FakeBackend::open_starts`], or
    /// a poke while its `still` says no.
    pub(crate) fn hold_starts(&self) {
        lock(&self.0.gate.state).held = true;
    }

    /// Lets blocked and later starts go on.
    pub(crate) fn open_starts(&self) {
        lock(&self.0.gate.state).held = false;
        self.0.gate.changed.notify_all();
    }

    /// A look of every held start: each asks its `still` once; a no ends
    /// that start with an error, a yes keeps it held. The hold is kept.
    pub(crate) fn poke_starts(&self) {
        lock(&self.0.gate.state).pokes += 1;
        self.0.gate.changed.notify_all();
    }

    /// Waits until `start` has been entered `count` times.
    pub(crate) fn wait_starts(&self, count: u64) {
        let gate = lock(&self.0.gate.state);
        let _gate = self
            .0
            .gate
            .changed
            .wait_while(gate, |state| state.entered < count)
            .unwrap_or_else(PoisonError::into_inner);
    }

    /// Releases every child and joins every thread they run. Call when
    /// the host has let go of them all (ended, or dropped and finished).
    pub(crate) fn join_children(&self) {
        for child in self.children() {
            child.release();
            child.join();
        }
    }

    /// Counts the start and waits while starts are held; false when a
    /// poke's ask of `still` said no. A held start asks only when poked,
    /// so one nobody pokes goes on only at `open_starts`, as a start with
    /// no question would. `still` is asked with the gate's mutex released;
    /// a poke during the ask is not lost (`pokes` moved past `seen`).
    fn enter_start(&self, still: &dyn Fn() -> bool) -> bool {
        let gate = &self.0.gate;
        let mut state = lock(&gate.state);
        state.entered += 1;
        gate.changed.notify_all();
        let mut seen = state.pokes;
        loop {
            state = gate
                .changed
                .wait_while(state, |s| s.held && s.pokes == seen)
                .unwrap_or_else(PoisonError::into_inner);
            if !state.held {
                return true;
            }
            seen = state.pokes;
            drop(state);
            if !still() {
                return false;
            }
            state = lock(&gate.state);
        }
    }

    fn spawn_child(&self, script: &Script, region: &Arc<FakeRegion>) -> Started<FakeBackend> {
        let state = &self.0;
        let to_child = if matches!(script, Script::FullChannel) {
            0
        } else {
            64 * 16
        };
        let (host_tx, child_rx, child_wake, _) = pipe_on(to_child, None);
        let (child_tx, host_rx, mut host_wake, notify) =
            pipe_on(64 * state.records_to_host, Some(&state.clock));
        let process = FakeProcess::on(Some(&state.clock));
        if matches!(script, Script::Ignores | Script::PanicsBeforeRecord) {
            process.ignore();
        }
        if matches!(script, Script::PanicsBeforeRecord) {
            host_wake.panic_on_waker();
        }
        let system = match script {
            Script::NeverOpens => FakeSystem::new().gated(),
            Script::FailsOpen(error) => FakeSystem::new().failing_open(*error),
            Script::DiesAtOnce => FakeSystem::new().panicking_open(),
            _ => FakeSystem::new(),
        };
        let closing = system.clone();
        process.on_exit(Box::new(move || closing.close()));
        let probe = child_rx.probe();
        let to_child = child_rx.probe();
        if state.sends_held.load(Ordering::SeqCst) {
            to_child.hold_puts();
        }
        let host = host_rx.probe();
        if let Some(hook) = lock(&state.next_entry).take() {
            host_wake.on_entry(hook);
        }
        if state.frames_first.load(Ordering::SeqCst) {
            host_wake.frames_first();
        }
        let to_host = Arc::new(Mutex::new(child_tx));
        let side = ChildSide::new(
            Arc::clone(region),
            Arc::clone(&to_host),
            child_rx,
            child_wake,
            notify.clone(),
            Ender::new(process.exit()),
        );
        let handles = Arc::new(Mutex::new(Some(ChildHandles {
            to_host,
            states: side.states(),
            logger: side.logger(),
        })));
        let gone = Arc::clone(&handles);
        process.on_exit(Box::new(move || drop(lock(&gone).take())));
        let exit = process.exit();
        let running = system.clone();
        let camera = process.spawn(move || {
            let code = run_until(&running, side, true);
            exit(code)
        });
        let child = Arc::new(FakeChild {
            process: Arc::clone(&process),
            system,
            region: Arc::clone(region),
            notify,
            handles,
            host,
            to_child,
            probe,
            camera: Mutex::new(Some(camera)),
        });
        // Under the gate's lock, which `child` holds while it looks at the
        // list and until it sleeps: else this notify could fall between
        // its look and its sleep, and be lost.
        {
            let _gate = lock(&state.gate.state);
            lock(&state.children).push(child);
        }
        state.gate.changed.notify_all();
        Started {
            region: Arc::clone(region),
            sender: host_tx,
            receiver: host_rx,
            wake: host_wake,
            child: process,
        }
    }
}

impl Backend for FakeBackend {
    type Region = FakeRegion;
    type Sender = FakeSender;
    type Receiver = FakeReceiver;
    type Wake = FakeWake;

    fn start(
        &self,
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
        still: &dyn Fn() -> bool,
    ) -> Result<Started<FakeBackend>, StartError> {
        // Before the script is popped: a start given up makes no child
        // and spends no script.
        if !self.enter_start(still) {
            return Err(StartError);
        }
        let script = lock(&self.0.scripts).pop_front().unwrap_or(Script::Opens);
        if matches!(script, Script::FailsStart) {
            return Err(StartError);
        }
        let region = Arc::new(FakeRegion::new(words_for(size).ok_or(StartError)?));
        init(region.words());
        Ok(self.spawn_child(&script, &region))
    }

    fn policy(&self, device: &DeviceId, when_gone: WhenGone) -> Box<dyn ReopenPolicy> {
        if let Some(policies) = &self.0.policies {
            return policies(device, when_gone);
        }
        Box::new(FakePolicy {
            device: device.clone(),
            when_gone,
            book: Arc::clone(&self.0.book),
            counts: Arc::default(),
            under_way: false,
            wanted: false,
            merged: None,
            closing: false,
        })
    }

    fn log_line(&self, code: u16) -> Option<&'static str> {
        (code == FAKE_LOG_CODE).then_some("the fake backend's line")
    }
}

/// The one log code the fake backend knows.
pub(crate) const FAKE_LOG_CODE: u16 = 0x0100;

fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A call the host made of a [`FakePolicy`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Call {
    Attach,
    Request(ReopenCause),
    State(ChildState),
    DeviceRule(LookUp),
    Reopened(DeviceId),
    Answered(Answer),
    Withdrawn,
    Acted,
    Lost(CaptureErrorKind),
    ListingChecked,
    Closing,
}

/// What the fake policies recorded, and what they share with their
/// timeout hooks (atomics only, as a policy's hook must).
#[derive(Default)]
pub(crate) struct PolicyBook {
    calls: Mutex<Vec<Call>>,
    changed: Condvar,
    /// A state record acts as a request does.
    act_on_state: AtomicBool,
    /// The device is known not listed.
    gone: AtomicBool,
    /// The stored loss's kind, as `kind_code`; 0: none.
    stored: AtomicU8,
    /// The hook asked for a listing check.
    check_wanted: AtomicBool,
    /// When the hook last asked, in milliseconds of capture time; 0: never.
    last_ask: AtomicU64,
    /// `reopening` while a request is set or a reopen is unanswered.
    reopening: AtomicBool,
    /// A user's request under `OpenDefault` may open the system's default
    /// (macOS' rule) rather than the first listed (Windows').
    default_look_up: AtomicBool,
    /// The publisher's counts, as attached.
    counts: OnceLock<Counts>,
    /// What the hook answers above everything else, as `kind_code`; 0:
    /// nothing set.
    silence: AtomicU8,
    /// Whether frames arrived, by the attached counts, at each `lost`.
    delivering_at_losses: Mutex<Vec<bool>>,
    /// Each call with the frames and the errors the publisher had put out
    /// when it was made, by the attached counts (0 before the attach).
    counts_at: Mutex<Vec<(Call, (u64, u64))>>,
}

impl PolicyBook {
    /// Every call so far.
    pub(crate) fn calls(&self) -> Vec<Call> {
        lock(&self.calls).clone()
    }

    /// Waits until a call satisfies `done`; never returns otherwise (the
    /// test's timeout is the oracle).
    pub(crate) fn wait_for(&self, done: impl Fn(&[Call]) -> bool) {
        let calls = lock(&self.calls);
        drop(
            self.changed
                .wait_while(calls, |calls| !done(calls))
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Waits until `call` has been made `count` times.
    pub(crate) fn wait_count(&self, call: &Call, count: usize) {
        self.wait_for(|calls| calls.iter().filter(|c| *c == call).count() >= count);
    }

    /// From now on a user's look-up falls back to the system's default.
    pub(crate) fn use_the_default(&self) {
        self.default_look_up.store(true, Ordering::SeqCst);
    }

    /// From now on a state record acts.
    pub(crate) fn act_on_states(&self) {
        self.act_on_state.store(true, Ordering::SeqCst);
    }

    /// From now on the timeout hook answers `kind`, whatever else holds.
    pub(crate) fn answer_silences_with(&self, kind: CaptureErrorKind) {
        self.silence.store(kind_code(kind), Ordering::SeqCst);
    }

    /// Whether the hook asked for a listing check not yet made.
    pub(crate) fn check_wanted(&self) -> bool {
        self.check_wanted.load(Ordering::SeqCst)
    }

    /// Whether frames arrive, by the attached counts.
    pub(crate) fn delivering(&self) -> bool {
        self.counts.get().is_some_and(Counts::delivering)
    }

    /// Whether frames arrived at each `lost`, in order: false once an error
    /// was published after the last frame.
    pub(crate) fn delivering_at_losses(&self) -> Vec<bool> {
        lock(&self.delivering_at_losses).clone()
    }

    /// The errors the publisher had put out when `call` was first made.
    pub(crate) fn failed_at(&self, call: &Call) -> Option<u64> {
        self.counts_at(call).map(|(_, failed)| failed)
    }

    /// The frames the publisher had handed on when `call` was first made.
    pub(crate) fn published_at(&self, call: &Call) -> Option<u64> {
        self.counts_at(call).map(|(published, _)| published)
    }

    fn counts_at(&self, call: &Call) -> Option<(u64, u64)> {
        lock(&self.counts_at)
            .iter()
            .find(|(made, _)| made == call)
            .map(|(_, counts)| *counts)
    }

    /// The frames handed on and the errors put out so far (0, 0 before the
    /// attach).
    pub(crate) fn counts_now(&self) -> (u64, u64) {
        self.counts.get().map_or((0, 0), Counts::now)
    }

    /// Says the device is known gone (or not).
    pub(crate) fn set_gone(&self, gone: bool) {
        self.gone.store(gone, Ordering::SeqCst);
    }

    /// Whether the device is known gone.
    pub(crate) fn gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    fn record(&self, call: Call) {
        let counts = self.counts_now();
        lock(&self.counts_at).push((call.clone(), counts));
        lock(&self.calls).push(call);
        self.changed.notify_all();
    }
}

/// A small, real-shaped policy for the host's tests: a request acts
/// unless a reopen is under way (it joins it then); a reopen is under way
/// from its `Act` until it is answered; a user's request under
/// [`WhenGone::OpenDefault`] may open the first listed device; the hook
/// answers `NotFound` while the device is known gone, else the stored
/// loss, else a plain timeout, and asks for a listing check at most once
/// a second while the device is not known gone. Records every call.
struct FakePolicy {
    device: DeviceId,
    when_gone: WhenGone,
    book: Arc<PolicyBook>,
    counts: Arc<OnceLock<Counts>>,
    under_way: bool,
    wanted: bool,
    merged: Option<ReopenCause>,
    closing: bool,
}

impl FakePolicy {
    fn ask(&mut self) -> Asked {
        if self.closing {
            return Asked::Nothing;
        }
        if self.under_way {
            return Asked::Join;
        }
        self.under_way = true;
        self.wanted = true;
        self.book.reopening.store(true, Ordering::SeqCst);
        Asked::Act
    }
}

impl ReopenPolicy for FakePolicy {
    fn attach(&mut self, counts: Counts) {
        let _ = self.book.counts.set(counts.clone());
        let _ = self.counts.set(counts);
        self.book.record(Call::Attach);
    }

    fn request(&mut self, cause: ReopenCause, _now: CaptureTime) -> Asked {
        self.book.record(Call::Request(cause));
        if self.merged != Some(ReopenCause::User) {
            self.merged = Some(cause);
        }
        self.ask()
    }

    fn state(&mut self, what: ChildState, _now: CaptureTime) -> Asked {
        self.book.record(Call::State(what));
        if self.book.act_on_state.load(Ordering::SeqCst) {
            self.ask()
        } else {
            Asked::Nothing
        }
    }

    fn wants_reopen(&self) -> bool {
        self.wanted
    }

    fn device_rule(&mut self) -> DeviceRule {
        let look_up = match (self.when_gone, self.merged) {
            (WhenGone::OpenDefault, Some(ReopenCause::User))
                if self.book.default_look_up.load(Ordering::SeqCst) =>
            {
                LookUp::TheDeviceOrDefault
            }
            (WhenGone::OpenDefault, Some(ReopenCause::User)) => LookUp::TheDeviceOrFirstListed,
            _ => LookUp::TheDevice,
        };
        self.book.record(Call::DeviceRule(look_up));
        DeviceRule {
            device: self.device.clone(),
            look_up,
        }
    }

    fn reopened(&mut self, device: &DeviceId, _now: CaptureTime) {
        self.book.gone.store(false, Ordering::SeqCst);
        self.book.record(Call::Reopened(device.clone()));
    }

    fn answered(&mut self, answer: Answer, _now: CaptureTime) {
        self.under_way = false;
        self.wanted = false;
        self.merged = None;
        self.book.reopening.store(false, Ordering::SeqCst);
        if answer == Answer::NoDevice {
            self.book.gone.store(true, Ordering::SeqCst);
        }
        self.book.record(Call::Answered(answer));
    }

    fn withdrawn(&mut self, _now: CaptureTime) {
        self.book.record(Call::Withdrawn);
    }

    fn acted(&mut self, _now: CaptureTime) {
        self.book.stored.store(0, Ordering::SeqCst);
        self.book.record(Call::Acted);
    }

    fn lost(&mut self, kind: CaptureErrorKind, _now: CaptureTime) {
        self.book.stored.store(kind_code(kind), Ordering::SeqCst);
        let delivering = self.book.delivering();
        lock(&self.book.delivering_at_losses).push(delivering);
        self.book.record(Call::Lost(kind));
    }

    fn timeout_hook(&mut self, clock: Clock) -> TimeoutHook {
        let (book, counts) = (Arc::clone(&self.book), Arc::clone(&self.counts));
        Arc::new(move || {
            if let Some(counts) = counts.get() {
                counts.mark_not_delivering();
            }
            if let Some(kind) = kind_of_code(book.silence.load(Ordering::SeqCst)) {
                return Some(StageError::capture(kind));
            }
            if book.gone.load(Ordering::SeqCst) {
                return Some(StageError::capture(CaptureErrorKind::NotFound));
            }
            let now = u64::try_from(clock().as_duration().as_millis())
                .unwrap_or(u64::MAX)
                .max(1);
            let last = book.last_ask.load(Ordering::SeqCst);
            if (last == 0 || now.saturating_sub(last) >= 1000)
                && book
                    .last_ask
                    .compare_exchange(last, now, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                book.check_wanted.store(true, Ordering::SeqCst);
            }
            kind_of_code(book.stored.load(Ordering::SeqCst)).map(StageError::capture)
        })
    }

    fn wants_listing_check(&self, _now: CaptureTime) -> bool {
        self.book.check_wanted.load(Ordering::SeqCst)
    }

    fn listing_checked(&mut self, listed: &Result<Vec<Device>, StageError>, _now: CaptureTime) {
        self.book.check_wanted.store(false, Ordering::SeqCst);
        if let Ok(listed) = listed {
            let gone = !listed.iter().any(|device| device.id == self.device);
            self.book.gone.store(gone, Ordering::SeqCst);
        }
        self.book.record(Call::ListingChecked);
    }

    fn known_gone(&self) -> bool {
        self.book.gone.load(Ordering::SeqCst)
    }

    fn reopening(&self, _now: CaptureTime) -> bool {
        self.book.reopening.load(Ordering::SeqCst)
    }

    fn closing(&mut self) {
        self.closing = true;
        self.under_way = false;
        self.wanted = false;
        self.book.reopening.store(false, Ordering::SeqCst);
        self.book.record(Call::Closing);
    }
}

const KINDS: [CaptureErrorKind; 8] = [
    CaptureErrorKind::Permission,
    CaptureErrorKind::NoCamera,
    CaptureErrorKind::NotFound,
    CaptureErrorKind::Busy,
    CaptureErrorKind::FormatNotOffered,
    CaptureErrorKind::Timeout,
    CaptureErrorKind::Other,
    CaptureErrorKind::ProcessNotStarted,
];

fn kind_code(kind: CaptureErrorKind) -> u8 {
    KINDS
        .iter()
        .position(|known| *known == kind)
        .and_then(|at| u8::try_from(at + 1).ok())
        .unwrap_or(0)
}

fn kind_of_code(code: u8) -> Option<CaptureErrorKind> {
    KINDS.get(usize::from(code).checked_sub(1)?).copied()
}

/// The in-process system beside a fake backend: it lists what the test
/// sets, can block its listing until released, and counts listings.
#[derive(Clone, Default)]
pub(crate) struct FakeListing(Arc<ListingState>);

#[derive(Default)]
struct ListingState {
    state: Mutex<ListingNow>,
    changed: Condvar,
}

#[derive(Default)]
struct ListingNow {
    devices: Option<Result<Vec<Device>, StageError>>,
    /// What `default_device` answers; the trait's default (the first
    /// listed) when `None`.
    default: Option<Result<Option<DeviceId>, StageError>>,
    held: bool,
    entered: u64,
}

impl FakeListing {
    /// A listing of [`FakeSystem::device`] alone.
    pub(crate) fn new() -> FakeListing {
        let listing = FakeListing::default();
        listing.set(Ok(vec![Device {
            id: FakeSystem::device(),
            name: String::from("Fake process camera"),
        }]));
        listing
    }

    /// What the next listings answer.
    pub(crate) fn set(&self, devices: Result<Vec<Device>, StageError>) {
        lock(&self.0.state).devices = Some(devices);
    }

    /// What `default_device` answers from now on.
    pub(crate) fn set_default(&self, default: Result<Option<DeviceId>, StageError>) {
        lock(&self.0.state).default = Some(default);
    }

    /// From now on a listing blocks until [`FakeListing::release`].
    pub(crate) fn hold(&self) {
        lock(&self.0.state).held = true;
    }

    /// Lets blocked and later listings go on.
    pub(crate) fn release(&self) {
        lock(&self.0.state).held = false;
        self.0.changed.notify_all();
    }

    /// Listings entered so far.
    pub(crate) fn entered(&self) -> u64 {
        lock(&self.0.state).entered
    }

    /// Waits until `count` listings were entered.
    pub(crate) fn wait_entered(&self, count: u64) {
        let state = lock(&self.0.state);
        drop(
            self.0
                .changed
                .wait_while(state, |s| s.entered < count)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }
}

impl Capture for FakeListing {
    type Camera = ();

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        let mut state = lock(&self.0.state);
        state.entered += 1;
        self.0.changed.notify_all();
        let state = self
            .0
            .changed
            .wait_while(state, |s| s.held)
            .unwrap_or_else(PoisonError::into_inner);
        state.devices.clone().unwrap_or(Ok(Vec::new()))
    }

    fn formats(&self, _device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        Ok(Vec::new())
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        let set = lock(&self.0.state).default.clone();
        match set {
            Some(default) => default,
            None => Ok(self.devices()?.into_iter().next().map(|device| device.id)),
        }
    }

    fn open(
        &self,
        _device: &DeviceId,
        _request: CaptureRequest,
    ) -> Result<((), Vec<FrameReceiver>), StageError> {
        Err(StageError::capture(CaptureErrorKind::Other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::WhenGone;
    use crate::convert::Layout;
    use crate::fake::FakePicture;
    use garim_core::FrameSize;
    use std::num::{NonZeroU8, NonZeroU32};

    const LONG: Duration = Duration::from_secs(3600);

    #[test]
    fn a_put_reaches_the_receiver_and_wakes_its_wake() {
        let (mut sender, mut receiver, mut wake, _) = pipe(8);
        assert_eq!(wake.wait(Duration::ZERO), Woke::TimedOut);
        assert_eq!(sender.put(&[1, 2, 3]), Put::Done);
        assert_eq!(wake.wait(LONG), Woke::Record);
        let mut into = [0; 2];
        assert_eq!(receiver.take(&mut into), Ok(2));
        assert_eq!(into, [1, 2]);
        assert_eq!(receiver.take(&mut into), Ok(1));
        assert_eq!(receiver.take(&mut into), Ok(0));
        assert_eq!(wake.waits(), 2);
    }

    #[test]
    fn a_full_queue_refuses_the_whole_record() {
        let (mut sender, mut receiver, _, _) = pipe(4);
        assert_eq!(sender.put(&[1, 2, 3]), Put::Done);
        assert_eq!(sender.put(&[4, 5]), Put::Full);
        let mut into = [0; 8];
        assert_eq!(receiver.take(&mut into), Ok(3));
        assert_eq!(sender.put(&[4, 5]), Put::Done);
        assert_eq!(receiver.take(&mut into), Ok(2));
        assert_eq!(&into[..2], &[4, 5]);
    }

    #[test]
    fn a_dropped_sender_is_the_peer_gone_after_the_bytes() {
        let (mut sender, mut receiver, mut wake, _) = pipe(8);
        assert_eq!(sender.put(&[7]), Put::Done);
        drop(sender);
        assert_eq!(wake.wait(LONG), Woke::Record);
        let mut into = [0; 8];
        assert_eq!(receiver.take(&mut into), Ok(1));
        assert_eq!(receiver.take(&mut into), Err(PeerGone));
        assert_eq!(wake.wait(LONG), Woke::PeerGone);
    }

    #[test]
    fn a_dropped_receiver_makes_a_put_peer_gone() {
        let (mut sender, receiver, _, _) = pipe(8);
        drop(receiver);
        assert_eq!(sender.put(&[1]), Put::PeerGone);
    }

    #[test]
    fn an_ask_is_sticky_and_returned_once() {
        let (_sender, _receiver, mut wake, _) = pipe(8);
        let waker = wake.waker();
        waker.ask();
        waker.ask();
        assert_eq!(wake.wait(LONG), Woke::Asked);
        assert_eq!(wake.wait(Duration::ZERO), Woke::TimedOut);
        // An ask from another thread during the wait.
        let asking = std::thread::spawn(move || waker.ask());
        assert_eq!(wake.wait(LONG), Woke::Asked);
        asking.join().unwrap();
    }

    #[test]
    fn an_ask_after_the_wake_dropped_does_nothing() {
        let (_sender, receiver, wake, _) = pipe(8);
        let waker = wake.waker();
        let probe = receiver.probe();
        drop(wake);
        waker.ask();
        assert!(!probe.asked());
    }

    #[test]
    fn the_entry_hook_runs_before_the_wait_blocks() {
        let (_sender, _receiver, mut wake, _) = pipe(8);
        let waker = wake.waker();
        wake.on_entry(Box::new(move || waker.ask()));
        assert_eq!(wake.wait(LONG), Woke::Asked);
    }

    #[test]
    fn a_frame_signal_wakes_once() {
        let (_sender, _receiver, mut wake, mut notify) = pipe(8);
        notify.frame();
        notify.frame();
        assert_eq!(wake.wait(LONG), Woke::Frame);
        assert_eq!(wake.wait(Duration::ZERO), Woke::TimedOut);
    }

    #[test]
    fn the_reader_is_gone_when_its_receiver_and_wake_drop() {
        let (_sender, receiver, wake, _) = pipe(8);
        let probe = receiver.probe();
        let reader = std::thread::spawn(move || drop((receiver, wake)));
        probe.wait_reader_gone();
        reader.join().unwrap();
    }

    #[test]
    fn the_fake_exit_keeps_the_first_code_and_ends_only_its_thread() {
        let process = FakeProcess::new();
        let hooks = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&hooks);
        process.on_exit(Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        }));
        let exit = process.exit();
        let first = process.spawn(move || exit(4));
        first.join().unwrap();
        let exit = process.exit();
        process.spawn(move || exit(1)).join().unwrap();
        assert_eq!(process.wait_code(), 4);
        assert!(process.has_exited());
        assert!(process.wait(Duration::ZERO));
        assert_eq!(hooks.load(Ordering::SeqCst), 1);
        assert_eq!(process.terminated(), 0);
        process.terminate();
        process.terminate();
        assert_eq!(process.terminated(), 2);
        assert_eq!(process.wait_code(), 4);
    }

    #[test]
    fn a_panic_on_a_fake_thread_is_not_swallowed() {
        let process = FakeProcess::new();
        let joined = process.spawn(|| panic!("a real panic")).join();
        assert!(joined.is_err());
        assert!(!process.has_exited());
    }

    fn size() -> FrameSize {
        FrameSize::new(4, 2).unwrap()
    }

    fn request() -> CaptureRequest {
        CaptureRequest {
            output_size: size(),
            fps: NonZeroU32::MIN,
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::NotFound,
        }
    }

    #[test]
    fn the_fake_system_counts_opens_and_delivers() {
        let system = FakeSystem::new();
        assert_eq!(system.opens(), 0);
        let (camera, mut receivers) = system.open(&FakeSystem::device(), request()).unwrap();
        assert_eq!(system.opens(), 1);
        let picture = FakePicture::marker(Layout::Bgra, size());
        system.deliver(
            &picture.picture(),
            CaptureTime::from_duration(Duration::from_millis(5)),
        );
        let frame = receivers[0].next_frame(Duration::ZERO).unwrap();
        assert_eq!(
            frame.frame().time(),
            CaptureTime::from_duration(Duration::from_millis(5))
        );
        drop(camera);
        assert!(receivers[0].next_frame(Duration::ZERO).is_err());
    }

    #[test]
    fn a_gated_open_waits_for_the_release_and_a_closed_one_fails() {
        let system = FakeSystem::new().gated();
        let opening = {
            let system = system.clone();
            std::thread::spawn(move || system.open(&FakeSystem::device(), request()).map(|_| ()))
        };
        system.wait_opens(1);
        system.release();
        assert!(opening.join().unwrap().is_ok());
        let system = FakeSystem::new().gated();
        let opening = {
            let system = system.clone();
            std::thread::spawn(move || system.open(&FakeSystem::device(), request()).map(|_| ()))
        };
        system.wait_opens(1);
        system.close();
        assert_eq!(
            opening.join().unwrap().err(),
            Some(StageError::capture(CaptureErrorKind::Other))
        );
    }
}
