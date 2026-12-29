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
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureTime, StageError};

use super::seams::{Exited, Notify, PeerGone, Put, Receiver, Region, Sender, Wake, Waker, Woke};
use crate::capture::{Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Ending, Ends};
use crate::convert::SourcePicture;
use crate::handoff::{FrameReceiver, Publisher, hand_off};

/// A zero-filled region of words (D9).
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

/// A channel's direction of at most `capacity` bytes in flight: its
/// sending half, its reading half, the wake over the reading half, and
/// the frame signal that wake sees.
pub(crate) fn pipe(capacity: usize) -> (FakeSender, FakeReceiver, FakeWake, FakeNotify) {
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
        }),
        changed: Condvar::new(),
    });
    (
        FakeSender(Arc::clone(&pipe)),
        FakeReceiver(Arc::clone(&pipe)),
        FakeWake {
            pipe: Arc::clone(&pipe),
            on_entry: None,
        },
        FakeNotify(pipe),
    )
}

/// The sending half; dropping it is the channel's end for the reader.
pub(crate) struct FakeSender(Arc<Pipe>);

impl Sender for FakeSender {
    fn put(&mut self, record: &[u8]) -> Put {
        let mut state = self.0.lock();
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

/// The wake over one direction; its ask is sticky (D3a).
pub(crate) struct FakeWake {
    pipe: Arc<Pipe>,
    on_entry: Option<EntryHook>,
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
}

impl Wake for FakeWake {
    fn wait(&mut self, timeout: Duration) -> Woke {
        if let Some(hook) = &mut self.on_entry {
            hook();
        }
        let mut state = self.pipe.lock();
        state.waits += 1;
        let ready = |s: &PipeState| s.asked || !s.bytes.is_empty() || s.frame || s.sender_gone;
        let (mut state, _) = self
            .pipe
            .changed
            .wait_timeout_while(state, timeout, |s| !ready(s))
            .unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut state.asked) {
            Woke::Asked
        } else if !state.bytes.is_empty() {
            Woke::Record
        } else if std::mem::take(&mut state.frame) {
            Woke::Frame
        } else if state.sender_gone {
            Woke::PeerGone
        } else {
            Woke::TimedOut
        }
    }

    fn waker(&self) -> Arc<dyn Waker> {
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

/// A process seen from both sides: the child's `exit`, the host's
/// [`Exited`].
pub(crate) struct FakeProcess {
    state: Mutex<ProcessState>,
    exited: Condvar,
    terminated: AtomicBool,
}

#[derive(Default)]
struct ProcessState {
    code: Option<u8>,
    on_exit: Vec<ExitHook>,
}

impl FakeProcess {
    /// A process that has not exited.
    pub(crate) fn new() -> Arc<FakeProcess> {
        Arc::new(FakeProcess {
            state: Mutex::default(),
            exited: Condvar::new(),
            terminated: AtomicBool::new(false),
        })
    }

    fn lock(&self) -> MutexGuard<'_, ProcessState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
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
    /// ends the calling thread.
    pub(crate) fn exit(self: &Arc<FakeProcess>) -> Arc<dyn Fn(u8) -> ! + Send + Sync> {
        let process = Arc::clone(self);
        Arc::new(move |code| {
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

    /// Whether [`Exited::terminate`] was called.
    pub(crate) fn terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

impl Exited for FakeProcess {
    fn has_exited(&self) -> bool {
        self.lock().code.is_some()
    }

    fn wait(&self, timeout: Duration) -> bool {
        let state = self.lock();
        let (state, _) = self
            .exited
            .wait_timeout_while(state, timeout, |s| s.code.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        state.code.is_some()
    }

    fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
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
    fn end(self: Box<Self>, now: std::time::Instant) -> Box<dyn Ending> {
        drop(self);
        Box::new(()).end(now)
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
        assert!(!process.terminated());
        process.terminate();
        process.terminate();
        assert!(process.terminated());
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
