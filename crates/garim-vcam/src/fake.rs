// SPDX-License-Identifier: GPL-3.0-or-later
//! Scriptable fakes of [`VirtualCamera`] and [`CameraUsageMonitor`] for
//! tests, behind the `fake` feature, which only `[dev-dependencies]` enable.
//!
//! [`FakeCamera`] sends through the same [`Staging::send`] and
//! [`Staging::resend`] as the macOS and Windows transports (the Linux
//! transport sends through [`Staging::lend_and_check`] and its resend is a
//! stub that always answers `NothingToSend`, issue #327), so tests of the send
//! convention exercise the shared check and the shared flag, not a copy of
//! them. The fakes allocate freely, except a send on a camera
//! built [`FakeCamera::with_ring`], which allocation-counting tests of the
//! frame path can stand on; they are never on the frame path of a shipped
//! build.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use garim_core::{
    Fallback, FrameError, FrameSize, OutputLoan, PolicyOutput, Published, Recovery, Stage,
    StageError,
};

#[doc(hidden)]
pub use crate::copy::copy_rows;
// For the criterion bench `benches/yuyv.rs`, a separate crate that can
// reach the Linux transport's converter only through something `pub`: the
// `fake` feature's module is the door benches already use (`copy_rows`
// above serves `benches/copy.rs` the same way). Hidden from the docs; not
// part of the fake transport.
#[doc(hidden)]
pub use crate::yuyv::convert;

pub use crate::setup::{FakeDriverSetup, fake_driver_setup as driver_setup};

use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals, Staging, VirtualCamera};
use crate::reader_watch::ReaderWatch;
use crate::sealed::Sealed;
use crate::usage::{CameraUsageMonitor, CameraUse, DeviceUid, DeviceUse};

/// What the fake's start answers while its driver is not present.
const ABSENT: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// A [`VirtualCamera`] whose "driver" records every byte string handed to
/// it, with scripted failures, room, presence and signals.
///
/// Its signals follow the real transports' writes: a start that tries
/// writes the session `NotFeeding` first; `WaitForDevice` then writes
/// `DriverAbsent` and no reader, another failure the reader count
/// `Unknown`, success nothing; a send that reaches the driver writes the
/// judged session (`Unknown`, or what [`FakeCamera::set_session`] scripted
/// last; `DriverAbsent` while the driver is not present), also when the
/// hand-off then fails by [`FakeCamera::fail_next_send`] or
/// [`FakeDriver::set_send_fails`]; stop writes `NotFeeding` and readers
/// `Unknown`.
pub struct FakeCamera {
    staging: Staging,
    wire: Wire,
    fail_start: Option<StageError>,
    /// Whether the camera rests ([`FakeDriver::set_resting`]).
    resting: bool,
    size: FrameSize,
    /// The policy and fallback of the last frame sent `Sent`: a resend of
    /// its bytes is recorded under them.
    last_sealed: (PolicyOutput, Option<Fallback>),
}

/// Everything the hand-off reaches but the staging buffer, so the hand-off
/// can run while [`Staging::send`] borrows the buffer.
struct Wire {
    feeding: bool,
    driver: FakeDriver,
    fail_send: Option<StageError>,
    /// What the next resend that has a frame to send answers instead of
    /// handing it off ([`FakeCamera::answer_next_resend`]).
    resend_answer: Option<SendOutcome>,
    /// What a send that reaches the driver judges the session to be.
    judged: SessionState,
    sent: Vec<Vec<u8>>,
    last: Arc<Mutex<Vec<u8>>>,
    /// Holds no slot until [`FakeCamera::with_ring`] gives it some.
    observed: Arc<Observed>,
    signals: Signals,
}

impl Wire {
    /// The hand-off of a send and of a resend: `bytes` under `policy` and
    /// `fallback`, recorded with `resent`.
    fn deliver(
        &mut self,
        bytes: &[u8],
        policy: PolicyOutput,
        fallback: Option<Fallback>,
        resent: bool,
    ) -> Result<SendOutcome, StageError> {
        if !self.feeding {
            return Ok(SendOutcome::NotFeeding);
        }
        let present = self.driver.present();
        // The macOS transport judges the session AFTER the hand-off
        // (`SinkCamera::send_with`). The fake judges first only so that a
        // test woken by the recorded frame reads a fresh session; this
        // order is not macOS's.
        let session = if present {
            self.judged
        } else {
            SessionState::DriverAbsent
        };
        self.signals.set_session(session);
        // Room before presence, as the macOS transport checks them.
        if !self.driver.state.room.load(Ordering::Acquire) {
            Ok(SendOutcome::Dropped)
        } else if !present {
            Err(ABSENT)
        } else if let Some(error) = self.fail_send.take() {
            Err(error)
        } else if let Some(error) = self.driver.send_fails() {
            Err(error)
        } else {
            let mut shown = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            shown.clear();
            shown.extend_from_slice(bytes);
            drop(shown);
            if !self.observed.record(bytes, policy, fallback, resent) {
                self.sent.push(bytes.to_vec());
            }
            Ok(SendOutcome::Sent)
        }
    }
}

impl FakeCamera {
    /// A stopped camera with room and a present driver, whose staging
    /// buffer has `size`. Fails as [`garim_core::FrameBuffer::new`] does.
    pub fn new(size: FrameSize) -> Result<FakeCamera, FrameError> {
        Ok(FakeCamera {
            staging: Staging::new(size)?,
            wire: Wire {
                feeding: false,
                driver: FakeDriver {
                    state: Arc::new(DriverState {
                        present: AtomicBool::new(true),
                        room: AtomicBool::new(true),
                        start_calls: AtomicU64::new(0),
                        start_tries: AtomicU64::new(0),
                        start_fails: Mutex::new(None),
                        send_fails: Mutex::new(None),
                        resting: AtomicBool::new(false),
                        resend_panics: AtomicBool::new(false),
                    }),
                },
                fail_send: None,
                resend_answer: None,
                judged: SessionState::Unknown,
                sent: Vec::new(),
                last: Arc::new(Mutex::new(Vec::new())),
                observed: Arc::new(Observed::default()),
                signals: Signals::new(),
            },
            fail_start: None,
            resting: false,
            size,
            last_sealed: (PolicyOutput::Neutral, None),
        })
    }

    /// A handle that scripts the driver's presence and room and counts the
    /// starts, from any thread, also after the camera moved to the output
    /// thread.
    pub fn driver(&self) -> FakeDriver {
        self.wire.driver.clone()
    }

    /// This camera, recording the last `frames` frames it sends (0 counts
    /// as 1) into a ring allocated here, so a send allocates nothing. Such
    /// a camera no longer adds to [`FakeCamera::sent`]; its frames are read
    /// through [`FakeCamera::observer`], also by observers taken before
    /// this call, since the ring goes into the state they share.
    pub fn with_ring(self, frames: usize) -> FakeCamera {
        let pixels = u64::from(self.size.width()) * u64::from(self.size.height());
        // A staging buffer of this size was allocated already, so the
        // product fits; the fallback only keeps this free of a panic.
        let bytes = usize::try_from(pixels * 4).unwrap_or(0);
        let slots = (0..frames.max(1))
            .map(|_| Slot {
                policy: PolicyOutput::Neutral,
                fallback: None,
                resent: false,
                bytes: Vec::with_capacity(bytes),
            })
            .collect();
        self.wire.observed.lock().slots = slots;
        self
    }

    /// A handle that counts this camera's [`SendOutcome::Sent`] frames and
    /// reads those its ring still holds, from any thread. Without a ring it
    /// counts and holds no record.
    pub fn observer(&self) -> SentObserver {
        SentObserver {
            observed: Arc::clone(&self.wire.observed),
        }
    }

    /// Every byte string handed to the driver, oldest first; always empty
    /// for a camera built [`FakeCamera::with_ring`].
    pub fn sent(&self) -> &[Vec<u8>] {
        &self.wire.sent
    }

    /// A handle on what the driver shows: a copy of the last bytes sent,
    /// as the macOS extension keeps its last frame.
    pub fn reader(&self) -> FakeReader {
        FakeReader {
            last: Arc::clone(&self.wire.last),
        }
    }

    /// Makes the next hand-off fail with `error`, after the proof was
    /// checked, or the next resend; nothing is sent.
    pub fn fail_next_send(&mut self, error: StageError) {
        self.wire.fail_send = Some(error);
    }

    /// Makes the next resend that has a frame to send answer `outcome`
    /// without handing the frame off; like any answer but `Sent`, it
    /// leaves nothing to resend. For outcomes the fake cannot reach by
    /// itself (a resend answering `NotFeeding`).
    pub fn answer_next_resend(&mut self, outcome: SendOutcome) {
        self.wire.resend_answer = Some(outcome);
    }

    /// Makes the next [`VirtualCamera::start`] fail with `error`.
    pub fn fail_next_start(&mut self, error: StageError) {
        self.fail_start = Some(error);
    }

    /// Scripts the reader count the signals report.
    pub fn set_readers(&self, readers: ReaderCount) {
        self.wire.signals.set_readers(readers);
    }

    /// Scripts the session state the signals report now, and what each
    /// later send that reaches a present driver judges it to be.
    pub fn set_session(&mut self, state: SessionState) {
        self.wire.judged = state;
        self.wire.signals.set_session(state);
    }

    /// While `false`, every send that would hand off returns
    /// [`SendOutcome::Dropped`], as a full driver queue does.
    pub fn set_room(&mut self, room: bool) {
        self.wire.driver.set_room(room);
    }

    /// Whether the camera was started and not stopped since.
    pub fn is_feeding(&self) -> bool {
        self.wire.feeding
    }
}

impl Sealed for FakeCamera {}

impl VirtualCamera for FakeCamera {
    fn send_with<F>(&mut self, make: F) -> Result<SendOutcome, StageError>
    where
        F: for<'a> FnOnce(OutputLoan<'a>) -> Option<Published<'a>>,
    {
        let wire = &mut self.wire;
        let last_sealed = &mut self.last_sealed;
        self.staging.send(make, |proof| {
            let sealed = (proof.policy(), proof.fallback());
            let outcome = wire.deliver(proof.bytes(), sealed.0, sealed.1, false);
            if outcome == Ok(SendOutcome::Sent) {
                *last_sealed = sealed;
            }
            outcome
        })
    }

    /// As the trait says; recorded under the policy and fallback of the
    /// frame it repeats, and seen by [`SentObserver::was_resent`]. Room,
    /// presence, [`FakeCamera::fail_next_send`] and
    /// [`FakeDriver::set_send_fails`] apply as to a send;
    /// [`FakeCamera::answer_next_resend`] and
    /// [`FakeDriver::set_resend_panics`] come before them.
    fn resend(&mut self) -> Result<SendOutcome, StageError> {
        let (policy, fallback) = self.last_sealed;
        let wire = &mut self.wire;
        self.staging.resend(|bytes| {
            assert!(
                !wire.driver.state.resend_panics.load(Ordering::Acquire),
                "scripted resend panic"
            );
            if let Some(outcome) = wire.resend_answer.take() {
                return Ok(outcome);
            }
            wire.deliver(bytes, policy, fallback, true)
        })
    }

    /// As the trait says; counts every call, and every try (a call that
    /// was not a present driver already fed). Every try, a rest and one
    /// that drops a feed whose driver went included, leaves nothing to
    /// resend.
    fn start(&mut self) -> Result<(), StageError> {
        let wire = &mut self.wire;
        let state = &wire.driver.state;
        state.start_calls.fetch_add(1, Ordering::AcqRel);
        if wire.feeding && wire.driver.present() {
            return Ok(());
        }
        wire.feeding = false;
        self.staging.forget();
        state.start_tries.fetch_add(1, Ordering::AcqRel);
        if state.resting.load(Ordering::Acquire) {
            if !self.resting {
                self.resting = true;
                wire.signals.set_session(SessionState::NotFeeding);
                wire.signals.set_session(SessionState::Owner);
                wire.signals.set_readers(ReaderCount::Known(0));
            }
            return Ok(());
        }
        self.resting = false;
        wire.signals.set_session(SessionState::NotFeeding);
        let error = match self.fail_start.take().or_else(|| wire.driver.start_fails()) {
            Some(error) => error,
            None if wire.driver.present() => {
                wire.feeding = true;
                return Ok(());
            }
            None => ABSENT,
        };
        if error.recovery == Recovery::WaitForDevice {
            wire.signals.set_session(SessionState::DriverAbsent);
            wire.signals.set_readers(ReaderCount::Known(0));
        } else {
            wire.signals.set_readers(ReaderCount::Unknown);
        }
        Err(error)
    }

    fn stop(&mut self) {
        self.wire.feeding = false;
        self.staging.forget();
        self.resting = false;
        self.wire.signals.set_session(SessionState::NotFeeding);
        self.wire.signals.set_readers(ReaderCount::Unknown);
    }

    fn signals(&self) -> Signals {
        self.wire.signals.clone()
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        self.stop();
    }
}

/// A [`FakeCamera`]'s driver as a test scripts and counts it from any
/// thread; see [`FakeCamera::driver`].
#[derive(Clone)]
pub struct FakeDriver {
    state: Arc<DriverState>,
}

struct DriverState {
    present: AtomicBool,
    room: AtomicBool,
    start_calls: AtomicU64,
    start_tries: AtomicU64,
    start_fails: Mutex<Option<StageError>>,
    send_fails: Mutex<Option<StageError>>,
    resting: AtomicBool,
    resend_panics: AtomicBool,
}

impl FakeDriver {
    /// While `false` the driver has gone: a start fails with
    /// `WaitForDevice`, and a send that has room fails with it too.
    pub fn set_present(&self, present: bool) {
        self.state.present.store(present, Ordering::Release);
    }

    /// While `false`, every send that would hand off returns
    /// [`SendOutcome::Dropped`], as a full driver queue does.
    pub fn set_room(&self, room: bool) {
        self.state.room.store(room, Ordering::Release);
    }

    /// While `Some`, every start that tries fails with `error`, until
    /// cleared with `None`. The device stays listed, so the start writes
    /// what the real transport writes on that path: the session
    /// `NotFeeding` and the readers `Unknown`; or, for an error whose
    /// recovery is `WaitForDevice`, `DriverAbsent` and readers `Known(0)`.
    /// A one-shot [`FakeCamera::fail_next_start`] comes first.
    ///
    /// A camera already fed is not made to fail: its start returns `Ok`
    /// while the driver is present, as the real transport does while its
    /// watch says present. To make a fed camera fail, call
    /// [`FakeDriver::set_present`] with `false` and then `true`. With the
    /// driver absent and an error whose recovery is not `WaitForDevice`,
    /// the start returns that error and the session stays `NotFeeding`, as
    /// a one-shot failure does.
    pub fn set_start_fails(&self, error: Option<StageError>) {
        *self
            .state
            .start_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = error;
    }

    /// While `true`, Garim's Linux camera helper holds the device for this
    /// host: a start that is not already feeding answers `Ok` without
    /// feeding (the "resting" state of the Linux transport). On entering
    /// rest it writes the session `NotFeeding`, then `Owner` and the
    /// readers `Known(0)`; while it rests a start writes nothing and a
    /// send is [`SendOutcome::NotFeeding`]. Once `false`, the next start
    /// writes `NotFeeding` and tries as any start does. Comes before
    /// [`FakeDriver::set_start_fails`] and a one-shot failure, which apply
    /// only once it is released, and it rests even while the driver is
    /// absent (the real transport would read that as `DriverAbsent`;
    /// harmless for the app's tests, which script one or the other).
    pub fn set_resting(&self, resting: bool) {
        self.state.resting.store(resting, Ordering::Release);
    }

    /// While `true`, a resend that has a frame to send panics inside its
    /// hand-off, before anything reaches the driver, and leaves nothing to
    /// resend.
    pub fn set_resend_panics(&self, panics: bool) {
        self.state.resend_panics.store(panics, Ordering::Release);
    }

    /// While `Some`, every hand-off of a fed camera that has room and a
    /// present driver fails with `error` (a send and a resend), and nothing
    /// is recorded, until cleared with `None`; a hand-off then follows the
    /// other switches again at once. It is the failure of a hand-off by a
    /// present driver (`Retry` on macOS, `Fatal` on Windows); it is not
    /// for `WaitForDevice`, which no transport returns from a present
    /// driver. No room still answers [`SendOutcome::Dropped`] and an absent
    /// driver still answers its own error first, as the trait orders them;
    /// a one-shot [`FakeCamera::fail_next_send`] comes first and is
    /// consumed. A start is not affected. The session written is the
    /// judged one, as for any send that reaches the driver. The macOS
    /// transport differs once a frame has been sent: with a known reader
    /// and no frame taken for its owner window (2 s) it judges `NotOwner`,
    /// and `Owner` only within that window of a reader taking one; this
    /// fake writes the scripted value instead.
    pub fn set_send_fails(&self, error: Option<StageError>) {
        *self
            .state
            .send_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = error;
    }

    fn send_fails(&self) -> Option<StageError> {
        *self
            .state
            .send_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn start_fails(&self) -> Option<StageError> {
        *self
            .state
            .start_fails
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Calls of [`VirtualCamera::start`] so far.
    pub fn start_calls(&self) -> u64 {
        self.state.start_calls.load(Ordering::Acquire)
    }

    /// Calls of [`VirtualCamera::start`] that tried, because no present
    /// driver was fed.
    pub fn start_tries(&self) -> u64 {
        self.state.start_tries.load(Ordering::Acquire)
    }

    fn present(&self) -> bool {
        self.state.present.load(Ordering::Acquire)
    }
}

/// What a [`FakeCamera`]'s driver shows; cloneable and readable from any
/// thread, also while the camera is inside `send_with`.
#[derive(Clone)]
pub struct FakeReader {
    last: Arc<Mutex<Vec<u8>>>,
}

impl FakeReader {
    /// A copy of the last bytes sent; empty before the first send.
    pub fn snapshot(&self) -> Vec<u8> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// One frame as the driver received it: a copy owned by the reader. Its
/// `Debug` prints the byte count, never the bytes, so a failed assertion
/// does not print a picture.
#[derive(Clone, PartialEq, Eq)]
pub struct Sent {
    /// The decision the frame was made under.
    pub policy: PolicyOutput,
    /// Why the frame is neutral, if it is.
    pub fallback: Option<Fallback>,
    /// The bytes handed to the driver.
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Sent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Sent")
            .field("policy", &self.policy)
            .field("fallback", &self.fallback)
            .field("byte_count", &self.bytes.len())
            .finish()
    }
}

/// [`SentObserver::wait_for`]'s guard ran out before a wake-up delivered
/// the count.
#[derive(thiserror::Error, Clone, Copy, PartialEq, Eq, Debug)]
#[error("{sent} frames were sent while {wanted} were waited for")]
pub struct ObserverTimeout {
    /// The count waited for.
    pub wanted: u64,
    /// The count when the guard ran out.
    pub sent: u64,
}

/// A cloneable, `Send` view of a [`FakeCamera`]'s sent frames, readable
/// while the camera sends on another thread.
#[derive(Clone)]
pub struct SentObserver {
    observed: Arc<Observed>,
}

impl SentObserver {
    /// Blocks until at least `count` frames were sent: returns at once if
    /// they were, otherwise when a send's wake-up delivers the count.
    /// `guard` bounds each wait between two wake-ups and exists only for a
    /// hung test: reaching it is always an error, even if the count is
    /// there by then, so a lost wake-up cannot hide as a slow pass.
    pub fn wait_for(&self, count: u64, guard: Duration) -> Result<(), ObserverTimeout> {
        let mut ring = self.observed.lock();
        while ring.sent < count {
            let (woken, wait) = self
                .observed
                .changed
                .wait_timeout(ring, guard)
                .unwrap_or_else(PoisonError::into_inner);
            ring = woken;
            if wait.timed_out() {
                return Err(ObserverTimeout {
                    wanted: count,
                    sent: ring.sent,
                });
            }
        }
        Ok(())
    }

    /// A copy of frame `n`, made on the caller's thread. `n` is the
    /// sequence number counted from 0 over the [`SendOutcome::Sent`] frames
    /// only. `None` when `n` was not sent yet or the ring has overwritten
    /// it, and always for a camera without a ring.
    pub fn record(&self, n: u64) -> Option<Sent> {
        let ring = self.observed.lock();
        let slot = ring.slot_of(n)?;
        Some(Sent {
            policy: slot.policy,
            fallback: slot.fallback,
            bytes: slot.bytes.clone(),
        })
    }

    /// Whether frame `n` was sent by [`VirtualCamera::resend`] rather than
    /// by [`VirtualCamera::send_with`]; `None` when [`SentObserver::record`]
    /// would be.
    pub fn was_resent(&self, n: u64) -> Option<bool> {
        Some(self.observed.lock().slot_of(n)?.resent)
    }

    /// How many frames were sent.
    pub fn sent(&self) -> u64 {
        self.observed.lock().sent
    }

    /// How many sent frames the ring no longer holds.
    pub fn overwritten(&self) -> u64 {
        let ring = self.observed.lock();
        ring.sent.saturating_sub(ring.len())
    }
}

/// What a [`FakeCamera`] shares with its observers.
#[derive(Default)]
struct Observed {
    ring: Mutex<Ring>,
    changed: Condvar,
}

impl Observed {
    fn lock(&self) -> MutexGuard<'_, Ring> {
        self.ring.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a sent frame and copies it into its slot, under one lock and
    /// into capacity reserved at construction: allocates nothing. Returns
    /// whether a ring holds it.
    fn record(
        &self,
        bytes: &[u8],
        policy: PolicyOutput,
        fallback: Option<Fallback>,
        resent: bool,
    ) -> bool {
        let mut ring = self.lock();
        let n = ring.sent;
        ring.sent += 1;
        let held = match ring.slot_index(n) {
            Some(index) => {
                let slot = &mut ring.slots[index];
                slot.policy = policy;
                slot.fallback = fallback;
                slot.resent = resent;
                slot.bytes.clear();
                slot.bytes.extend_from_slice(bytes);
                true
            }
            None => false,
        };
        drop(ring);
        self.changed.notify_all();
        held
    }
}

/// Frame `n` lives in slot `n % slots.len()` until frame `n + slots.len()`
/// is sent.
#[derive(Default)]
struct Ring {
    slots: Vec<Slot>,
    sent: u64,
}

impl Ring {
    fn len(&self) -> u64 {
        u64::try_from(self.slots.len()).unwrap_or(u64::MAX)
    }

    fn slot_index(&self, n: u64) -> Option<usize> {
        let len = self.len();
        if len == 0 {
            return None;
        }
        usize::try_from(n % len).ok()
    }

    fn slot_of(&self, n: u64) -> Option<&Slot> {
        let overwritten = n.saturating_add(self.len()) < self.sent;
        if n >= self.sent || overwritten {
            return None;
        }
        self.slots.get(self.slot_index(n)?)
    }
}

struct Slot {
    policy: PolicyOutput,
    fallback: Option<Fallback>,
    /// Sent by [`VirtualCamera::resend`].
    resent: bool,
    bytes: Vec<u8>,
}

/// A [`ReaderWatch`] whose count the test sets through the
/// [`FakeReaders`] returned with it; it reads `Unknown` until the first
/// [`FakeReaders::set`], as a real watch does before its first look.
pub fn reader_watch() -> (ReaderWatch, FakeReaders) {
    let signals = Signals::new();
    (ReaderWatch::fixed(signals.clone()), FakeReaders { signals })
}

/// The records `watch`'s scans have freed (ADR-0021: the host frees a
/// record whose heartbeat stood still); `None` off Windows and for a fake
/// watch. For the filter's graph tests, through the test host
/// (`examples/section_host.rs`). Hidden from the docs; not part of the fake
/// transport.
#[doc(hidden)]
pub fn reader_watch_frees(watch: &ReaderWatch) -> Option<u64> {
    watch.frees()
}

/// The handle that sets what a fake [`ReaderWatch`] reports; usable from
/// any thread.
pub struct FakeReaders {
    signals: Signals,
}

impl FakeReaders {
    /// What the watch's [`ReaderWatch::readers`] answers from now on.
    pub fn set(&self, readers: ReaderCount) {
        self.signals.set_readers(readers);
    }
}

/// A device's state as the fake "system" reports it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScriptedUse {
    /// Some program runs it.
    Running,
    /// Nothing runs it.
    NotRunning,
    /// Its state cannot be read.
    Unreadable,
}

/// A [`CameraUsageMonitor`] over a scripted device list. Changes made with
/// [`FakeUsageMonitor::set_device`] or [`FakeUsageMonitor::remove`] reach
/// the next snapshot, as a listener callback would deliver them; a change
/// made with [`FakeUsageMonitor::change_silently`] does not until something
/// makes the monitor read every device again.
pub struct FakeUsageMonitor {
    own: DeviceUid,
    system: Vec<(DeviceUid, ScriptedUse)>,
    cache: Vec<DeviceUse>,
    held: Option<DeviceUid>,
    stale: bool,
    list_fails: bool,
    reads: usize,
}

impl FakeUsageMonitor {
    /// A monitor with no devices that never reports `own`, Garim Camera's
    /// identifier.
    pub fn new(own: DeviceUid) -> FakeUsageMonitor {
        FakeUsageMonitor {
            own,
            system: Vec::new(),
            cache: Vec::new(),
            held: None,
            stale: true,
            list_fails: false,
            reads: 0,
        }
    }

    /// Adds `id` or changes its state, and delivers the change.
    pub fn set_device(&mut self, id: DeviceUid, state: ScriptedUse) {
        self.change_silently(id, state);
        self.stale = true;
    }

    /// Adds `id` or changes its state without delivering it: a missed
    /// callback.
    pub fn change_silently(&mut self, id: DeviceUid, state: ScriptedUse) {
        match self.system.iter_mut().find(|(known, _)| *known == id) {
            Some(entry) => entry.1 = state,
            None => self.system.push((id, state)),
        }
    }

    /// Removes `id` and delivers the change.
    pub fn remove(&mut self, id: &DeviceUid) {
        self.system.retain(|(known, _)| known != id);
        self.stale = true;
    }

    /// While `true`, the device list cannot be read.
    pub fn fail_list(&mut self, fails: bool) {
        self.list_fails = fails;
    }

    /// How many times every device was read.
    pub fn reads(&self) -> usize {
        self.reads
    }

    fn read_every_device(&mut self) {
        self.reads += 1;
        self.cache.clear();
        for (id, scripted) in &self.system {
            if *id == self.own {
                continue;
            }
            let state = if self.held.as_ref() == Some(id) {
                CameraUse::InUseByGarim
            } else {
                match scripted {
                    ScriptedUse::Running => CameraUse::InUse,
                    ScriptedUse::NotRunning => CameraUse::NotInUse,
                    ScriptedUse::Unreadable => CameraUse::Unknown,
                }
            };
            self.cache.push(DeviceUse {
                id: id.clone(),
                state,
            });
        }
        self.stale = false;
    }
}

/// The device list could not be read.
const LIST_UNREADABLE: StageError = StageError {
    stage: garim_core::Stage::Output,
    recovery: garim_core::Recovery::Retry,
};

impl Sealed for FakeUsageMonitor {}

impl CameraUsageMonitor for FakeUsageMonitor {
    fn snapshot(&mut self) -> Result<&[DeviceUse], StageError> {
        if self.list_fails {
            self.cache.clear();
            self.stale = true;
            return Err(LIST_UNREADABLE);
        }
        if self.stale {
            self.read_every_device();
        }
        Ok(&self.cache)
    }

    fn set_held(&mut self, held: Option<&DeviceUid>) {
        self.held = held.cloned();
        self.stale = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_core::test_support::{fake_plan, fixed_generation};
    use garim_core::{
        CaptureTime, Cover, CoverInput, CoverPlan, FrameBuffer, FrameMut, OutputFrame, PixelFormat,
        PolicyConfig, compose,
    };

    fn camera() -> FakeCamera {
        FakeCamera::new(FrameSize::new(6, 4).unwrap()).unwrap()
    }

    fn uid(name: &str) -> DeviceUid {
        DeviceUid(name.to_owned())
    }

    const ERROR: StageError = StageError {
        stage: garim_core::Stage::Output,
        recovery: garim_core::Recovery::Restart,
    };

    #[test]
    fn signals_start_not_started_with_readers_unknown() {
        let camera = camera();
        let signals = camera.signals();
        assert_eq!(signals.readers(), ReaderCount::Unknown);
        assert_eq!(signals.session(), SessionState::NotStarted);
    }

    #[test]
    fn a_start_is_counted_and_tries_only_when_not_fed() {
        let mut camera = camera();
        let driver = camera.driver();
        camera.start().unwrap();
        camera.start().unwrap();
        assert_eq!((driver.start_calls(), driver.start_tries()), (2, 1));
        assert_eq!(camera.signals().session(), SessionState::NotFeeding);
        driver.set_present(false);
        assert_eq!(camera.start(), Err(ABSENT));
        assert_eq!((driver.start_calls(), driver.start_tries()), (3, 2));
        assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
        assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
    }

    #[test]
    fn a_send_judges_the_session_and_an_absent_driver() {
        let mut camera = camera();
        camera.start().unwrap();
        take(&mut camera, &mut shot(1, PolicyOutput::NoPerson));
        assert_eq!(camera.signals().session(), SessionState::Unknown);
        camera.set_session(SessionState::Owner);
        take(&mut camera, &mut shot(2, PolicyOutput::NoPerson));
        assert_eq!(camera.signals().session(), SessionState::Owner);
        camera.driver().set_present(false);
        assert_eq!(
            try_take(&mut camera, &mut shot(3, PolicyOutput::NoPerson)),
            Err(ABSENT)
        );
        assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
    }

    #[test]
    fn fake_reader_count_change_is_delivered_latest_wins() {
        let camera = camera();
        let signals = camera.signals();
        camera.set_readers(ReaderCount::Known(1));
        camera.set_readers(ReaderCount::Known(0));
        camera.set_readers(ReaderCount::Known(3));
        assert_eq!(signals.readers(), ReaderCount::Known(3));
    }

    #[test]
    fn an_unknown_reader_count_stays_unknown() {
        let camera = camera();
        camera.set_readers(ReaderCount::Known(2));
        camera.set_readers(ReaderCount::Unknown);
        assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
        camera.set_readers(ReaderCount::Known(u32::MAX));
        assert_eq!(camera.signals().readers(), ReaderCount::Known(u32::MAX));
    }

    #[test]
    fn session_follows_scripted_transitions() {
        let mut camera = camera();
        let signals = camera.signals();
        for state in [
            SessionState::Owner,
            SessionState::NotOwner,
            SessionState::DriverAbsent,
            SessionState::Owner,
            SessionState::Unknown,
            SessionState::NotStarted,
            SessionState::NotFeeding,
        ] {
            camera.set_session(state);
            assert_eq!(signals.session(), state);
        }
    }

    #[test]
    fn signals_cross_threads() {
        let mut camera = camera();
        let signals = camera.signals();
        camera.set_readers(ReaderCount::Known(4));
        camera.set_session(SessionState::NotOwner);
        let seen = std::thread::spawn(move || (signals.readers(), signals.session()))
            .join()
            .unwrap();
        assert_eq!(seen, (ReaderCount::Known(4), SessionState::NotOwner));
    }

    #[test]
    fn a_failed_start_leaves_feeding_off() {
        let mut camera = camera();
        camera.fail_next_start(ERROR);
        assert_eq!(camera.start(), Err(ERROR));
        assert!(!camera.is_feeding());
        assert_eq!(camera.start(), Ok(()));
        assert!(camera.is_feeding());
    }

    #[test]
    fn a_start_keeps_failing_until_cleared() {
        let mut camera = camera();
        let driver = camera.driver();
        driver.set_start_fails(Some(ERROR));
        for _ in 0..3 {
            camera.set_readers(ReaderCount::Known(2));
            assert_eq!(camera.start(), Err(ERROR));
            assert_eq!(camera.signals().session(), SessionState::NotFeeding);
            assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
        }
        assert_eq!(driver.start_tries(), 3);
        driver.set_start_fails(None);
        assert_eq!(camera.start(), Ok(()));
        assert!(camera.is_feeding());
    }

    #[test]
    fn a_persistent_wait_for_device_reads_driver_absent() {
        let mut camera = camera();
        camera.driver().set_start_fails(Some(ABSENT));
        camera.set_readers(ReaderCount::Known(2));
        assert_eq!(camera.start(), Err(ABSENT));
        assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
        assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
    }

    /// While the driver rests (Garim's Linux helper holds the device), a
    /// start answers `Ok` without feeding, writing `NotFeeding` then
    /// `Owner` and readers `Known(0)` on entry and nothing after; once
    /// released, the next start writes `NotFeeding` and feeds, so `Ok`
    /// with `NotFeeding` marks the start that just succeeded.
    #[test]
    fn a_resting_driver_answers_ok_without_feeding_until_released() {
        use crate::camera::Written::{Readers, Session};
        let mut camera = camera();
        let driver = camera.driver();
        let signals = camera.signals();
        driver.set_resting(true);
        assert_eq!(camera.start(), Ok(()));
        let entry = [
            Session(SessionState::NotFeeding),
            Session(SessionState::Owner),
            Readers(ReaderCount::Known(0)),
        ];
        assert_eq!(signals.take_written(), entry);
        assert!(!camera.is_feeding());
        assert_eq!(camera.start(), Ok(()));
        assert_eq!(signals.take_written(), []);
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(
            try_take(&mut camera, &mut frame),
            Ok(SendOutcome::NotFeeding)
        );
        assert_eq!(signals.take_written(), []);
        driver.set_resting(false);
        assert_eq!(camera.start(), Ok(()));
        assert_eq!(signals.take_written(), [Session(SessionState::NotFeeding)]);
        assert!(camera.is_feeding());
    }

    #[test]
    fn the_one_shot_failure_comes_first() {
        const OTHER: StageError = StageError {
            stage: garim_core::Stage::Output,
            recovery: garim_core::Recovery::Retry,
        };
        let mut camera = camera();
        camera.driver().set_start_fails(Some(ERROR));
        camera.fail_next_start(OTHER);
        assert_eq!(camera.start(), Err(OTHER));
        assert_eq!(camera.start(), Err(ERROR));
    }

    #[test]
    fn a_set_failure_leaves_a_fed_camera_fed() {
        let mut camera = camera();
        let driver = camera.driver();
        camera.start().unwrap();
        camera.set_session(SessionState::Owner);
        driver.set_start_fails(Some(ERROR));
        assert_eq!(camera.start(), Ok(()));
        assert_eq!(camera.signals().session(), SessionState::Owner);
        assert_eq!(driver.start_tries(), 1);
        assert!(camera.is_feeding());
    }

    #[test]
    fn stop_makes_the_session_not_feeding() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.set_session(SessionState::Owner);
        camera.stop();
        assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    }

    #[test]
    fn stop_makes_the_readers_unknown() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.set_readers(ReaderCount::Known(2));
        camera.stop();
        assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    }

    #[test]
    fn start_and_stop_are_idempotent() {
        let mut camera = camera();
        assert!(!camera.is_feeding());
        camera.start().unwrap();
        camera.start().unwrap();
        assert!(camera.is_feeding());
        camera.stop();
        camera.stop();
        assert!(!camera.is_feeding());
    }

    fn monitor() -> FakeUsageMonitor {
        FakeUsageMonitor::new(uid("garim"))
    }

    fn states(monitor: &mut FakeUsageMonitor) -> Vec<(String, CameraUse)> {
        let snapshot = monitor.snapshot().unwrap();
        snapshot
            .iter()
            .map(|device| (device.id.0.clone(), device.state))
            .collect()
    }

    #[test]
    fn fake_usage_monitor_reports_unknown_as_unknown() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Unreadable);
        monitor.set_device(uid("b"), ScriptedUse::NotRunning);
        monitor.set_device(uid("c"), ScriptedUse::Running);
        assert_eq!(
            states(&mut monitor),
            [
                ("a".to_owned(), CameraUse::Unknown),
                ("b".to_owned(), CameraUse::NotInUse),
                ("c".to_owned(), CameraUse::InUse),
            ]
        );
    }

    #[test]
    fn garim_camera_is_never_reported() {
        let mut monitor = monitor();
        monitor.set_device(uid("garim"), ScriptedUse::Running);
        monitor.set_device(uid("a"), ScriptedUse::NotRunning);
        assert_eq!(
            states(&mut monitor),
            [("a".to_owned(), CameraUse::NotInUse)]
        );
    }

    #[test]
    fn the_held_device_is_in_use_by_garim() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Running);
        monitor.set_device(uid("b"), ScriptedUse::Running);
        monitor.set_held(Some(&uid("a")));
        assert_eq!(
            states(&mut monitor),
            [
                ("a".to_owned(), CameraUse::InUseByGarim),
                ("b".to_owned(), CameraUse::InUse),
            ]
        );
    }

    #[test]
    fn a_silent_change_is_not_seen_until_a_reread() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::NotRunning);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::NotInUse);
        monitor.change_silently(uid("a"), ScriptedUse::Running);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::NotInUse);
        monitor.set_device(uid("b"), ScriptedUse::NotRunning);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUse);
    }

    #[test]
    fn usage_is_reread_after_the_host_releases_its_camera() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Running);
        monitor.set_held(Some(&uid("a")));
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUseByGarim);
        let reads = monitor.reads();
        monitor.change_silently(uid("a"), ScriptedUse::NotRunning);
        monitor.set_held(None);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::NotInUse);
        assert!(monitor.reads() > reads);
    }

    #[test]
    fn an_unreadable_device_list_is_an_error_and_an_empty_snapshot() {
        let mut monitor = monitor();
        monitor.set_device(uid("a"), ScriptedUse::Running);
        assert_eq!(states(&mut monitor)[0].1, CameraUse::InUse);
        // Missed while the list is unreadable: what the caller saw before the
        // error must not come back afterwards.
        monitor.change_silently(uid("a"), ScriptedUse::NotRunning);
        monitor.fail_list(true);
        assert_eq!(monitor.snapshot(), Err(LIST_UNREADABLE));
        let reads = monitor.reads();
        monitor.fail_list(false);
        assert_eq!(
            states(&mut monitor),
            [("a".to_owned(), CameraUse::NotInUse)]
        );
        assert_eq!(monitor.reads(), reads + 1);
    }

    // --- the observer ----------------------------------------------------

    /// Fills the whole output with one byte, so each frame can be told apart.
    struct Fill(u8);

    impl Cover for Fill {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            out.plane_mut().0.fill(self.0);
            Ok(())
        }
    }

    /// A camera picture, a plan under `policy` and a cover filling `value`:
    /// made before a send, so the send itself is all an allocation count
    /// sees.
    struct Shot {
        input: FrameBuffer,
        plan: CoverPlan,
        cover: Fill,
    }

    const GUARD: Duration = Duration::from_secs(5);

    fn shot(value: u8, policy: PolicyOutput) -> Shot {
        let input = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap();
        let stamp = input.frame(fixed_generation(1), 0, zero()).stamp();
        Shot {
            plan: fake_plan(stamp, policy, &[]),
            input,
            cover: Fill(value),
        }
    }

    fn zero() -> CaptureTime {
        CaptureTime::from_duration(Duration::ZERO)
    }

    fn try_take(camera: &mut FakeCamera, shot: &mut Shot) -> Result<SendOutcome, StageError> {
        let config = PolicyConfig::default();
        camera.send_with(|loan| {
            let id = loan.id();
            let input = shot.input.frame(fixed_generation(1), 0, zero());
            compose(input, &shot.plan, &config, &mut shot.cover, loan)
                .publish(id)
                .ok()
        })
    }

    fn take(camera: &mut FakeCamera, shot: &mut Shot) -> SendOutcome {
        try_take(camera, shot).unwrap()
    }

    fn ringed(frames: usize) -> FakeCamera {
        let mut camera = camera().with_ring(frames);
        camera.start().unwrap();
        camera
    }

    fn filled(value: u8) -> Vec<u8> {
        vec![value; 6 * 4 * 4]
    }

    #[test]
    fn the_observer_sees_every_sent_frame_in_order() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        for value in 1..=3 {
            take(&mut camera, &mut shot(value, PolicyOutput::NoPerson));
        }
        take(&mut camera, &mut shot(9, PolicyOutput::Neutral));
        assert_eq!(observer.sent(), 4);
        for (n, value) in [(0, 1), (1, 2), (2, 3)] {
            let record = observer.record(n).unwrap();
            assert_eq!(record.policy, PolicyOutput::NoPerson);
            assert_eq!(record.fallback, None);
            assert_eq!(record.bytes, filled(value));
        }
        let neutral = observer.record(3).unwrap();
        assert_eq!(neutral.policy, PolicyOutput::Neutral);
        assert_eq!(neutral.fallback, Some(Fallback::NeutralPolicy));
        assert_ne!(neutral.bytes, filled(9));
        assert_eq!(observer.record(4), None);
        assert!(camera.sent().is_empty());
    }

    /// Ping-pong: the sender sends frame `k` and then waits for the waiter
    /// to acknowledge it, so the sender can never run ahead. A wait that
    /// returns before its count shows as `sent() == k - 1`; a lost wake-up
    /// shows as the guard's error.
    #[test]
    fn the_observer_wait_returns_when_the_count_is_reached() {
        const ROUNDS: u64 = 1000;
        let mut camera = ringed(2);
        let observer = camera.observer();
        let (ack, acked) = std::sync::mpsc::channel::<()>();
        let sender = std::thread::spawn(move || {
            let mut frame = shot(1, PolicyOutput::NoPerson);
            for _ in 0..ROUNDS {
                take(&mut camera, &mut frame);
                if acked.recv().is_err() {
                    break;
                }
            }
            camera
        });
        for k in 1..=ROUNDS {
            assert_eq!(observer.wait_for(k, GUARD), Ok(()));
            assert_eq!(observer.sent(), k);
            ack.send(()).unwrap();
        }
        drop(sender.join().unwrap());
    }

    #[test]
    fn the_observer_wait_times_out_with_its_guard() {
        let mut camera = ringed(2);
        let observer = camera.observer();
        take(&mut camera, &mut shot(1, PolicyOutput::NoPerson));
        assert_eq!(
            observer.wait_for(2, Duration::ZERO),
            Err(ObserverTimeout { wanted: 2, sent: 1 })
        );
        assert_eq!(observer.wait_for(1, Duration::ZERO), Ok(()));
    }

    #[test]
    fn a_ring_of_zero_or_one_keeps_one_record() {
        for frames in [0, 1] {
            let mut camera = ringed(frames);
            let observer = camera.observer();
            take(&mut camera, &mut shot(1, PolicyOutput::NoPerson));
            take(&mut camera, &mut shot(2, PolicyOutput::NoPerson));
            assert_eq!(observer.record(0), None, "ring of {frames}");
            assert_eq!(observer.record(1).unwrap().bytes, filled(2));
            assert_eq!(observer.overwritten(), 1, "ring of {frames}");
        }
    }

    #[test]
    fn an_observer_of_a_camera_without_a_ring_counts_but_keeps_no_record() {
        let mut camera = camera();
        camera.start().unwrap();
        let observer = camera.observer();
        take(&mut camera, &mut shot(1, PolicyOutput::NoPerson));
        assert_eq!(observer.sent(), 1);
        assert_eq!(observer.record(0), None);
        assert_eq!(observer.overwritten(), 1);
        assert_eq!(camera.sent(), [filled(1)]);
    }

    #[test]
    fn an_observer_taken_before_the_ring_sees_its_records() {
        let camera = camera();
        let observer = camera.observer();
        let mut camera = camera.with_ring(2);
        camera.start().unwrap();
        take(&mut camera, &mut shot(7, PolicyOutput::NoPerson));
        assert_eq!(observer.wait_for(1, Duration::ZERO), Ok(()));
        assert_eq!(observer.record(0).unwrap().bytes, filled(7));
    }

    #[test]
    fn a_refused_proof_is_not_recorded() {
        let mut camera = ringed(2);
        let observer = camera.observer();
        // Leaked: only a `'static` proof coerces to the closure's lifetime.
        let other: &'static mut FrameBuffer = Box::leak(Box::new(
            FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(6, 4).unwrap()).unwrap(),
        ));
        let refused = camera.send_with(move |_| {
            let foreign = OutputLoan::new(other.frame_mut());
            let id = foreign.id();
            OutputFrame::neutral(foreign).publish(id).ok()
        });
        assert!(refused.is_err());
        assert_eq!(observer.sent(), 0);
        assert_eq!(observer.record(0), None);
    }

    #[test]
    fn a_record_prints_no_byte_of_the_picture() {
        let mut camera = ringed(1);
        let observer = camera.observer();
        take(&mut camera, &mut shot(0xAB, PolicyOutput::NoPerson));
        let printed = format!("{:?}", observer.record(0).unwrap());
        assert!(!printed.contains("171"), "{printed}");
        assert!(!printed.to_lowercase().contains("ab,"), "{printed}");
        assert!(printed.contains("96"), "{printed}");
    }

    #[test]
    fn a_full_ring_overwrites_the_oldest_and_counts_it() {
        let mut camera = ringed(2);
        let observer = camera.observer();
        for value in 1..=5 {
            take(&mut camera, &mut shot(value, PolicyOutput::NoPerson));
        }
        assert_eq!(observer.overwritten(), 3);
        for n in 0..3 {
            assert_eq!(observer.record(n), None);
        }
        assert_eq!(observer.record(3).unwrap().bytes, filled(4));
        assert_eq!(observer.record(4).unwrap().bytes, filled(5));
    }

    #[test]
    fn only_sent_frames_are_recorded() {
        let mut camera = camera().with_ring(4);
        let observer = camera.observer();
        let outcome = take(&mut camera, &mut shot(1, PolicyOutput::NoPerson));
        assert_eq!(outcome, SendOutcome::NotFeeding);
        camera.start().unwrap();
        assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
        camera.set_room(false);
        let outcome = take(&mut camera, &mut shot(2, PolicyOutput::NoPerson));
        assert_eq!(outcome, SendOutcome::Dropped);
        camera.set_room(true);
        camera.fail_next_send(ERROR);
        let mut failing = shot(3, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut failing), Err(ERROR));
        assert_eq!(observer.sent(), 0);
        assert_eq!(observer.record(0), None);
        take(&mut camera, &mut shot(4, PolicyOutput::NoPerson));
        assert_eq!(observer.sent(), 1);
        assert_eq!(observer.record(0).unwrap().bytes, filled(4));
    }

    // --- sending again ---------------------------------------------------

    fn nothing_to_resend(camera: &mut FakeCamera, observer: &SentObserver) {
        let before = observer.sent();
        assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
        assert_eq!(observer.sent(), before);
    }

    #[test]
    fn a_resend_after_a_sent_frame_sends_the_same_bytes_with_a_new_stamp() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        // The fake stamps nothing; a new record of the same bytes is its
        // new send, marked as a resend.
        assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
        assert_eq!(observer.sent(), 2);
        assert_eq!(observer.record(1).unwrap().bytes, filled(3));
        assert_eq!(observer.was_resent(0), Some(false));
        assert_eq!(observer.was_resent(1), Some(true));
        assert_eq!(camera.reader().snapshot(), filled(3));
    }

    #[test]
    fn a_resend_after_nothing_to_send_sends_nothing() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn a_resend_after_a_not_feeding_send_sends_nothing() {
        let mut camera = camera().with_ring(4);
        let observer = camera.observer();
        let outcome = take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        assert_eq!(outcome, SendOutcome::NotFeeding);
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn a_resend_after_a_failed_send_sends_nothing() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        camera.fail_next_send(ERROR);
        assert_eq!(
            try_take(&mut camera, &mut shot(4, PolicyOutput::NoPerson)),
            Err(ERROR)
        );
        nothing_to_resend(&mut camera, &observer);
        take(&mut camera, &mut shot(5, PolicyOutput::NoPerson));
        camera.set_room(false);
        let outcome = take(&mut camera, &mut shot(6, PolicyOutput::NoPerson));
        assert_eq!(outcome, SendOutcome::Dropped);
        camera.set_room(true);
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn a_failed_resend_leaves_nothing_to_resend() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        camera.fail_next_send(ERROR);
        assert_eq!(camera.resend(), Err(ERROR));
        nothing_to_resend(&mut camera, &observer);
        take(&mut camera, &mut shot(4, PolicyOutput::NoPerson));
        camera.set_room(false);
        assert_eq!(camera.resend(), Ok(SendOutcome::Dropped));
        camera.set_room(true);
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn a_stop_then_start_leaves_nothing_to_resend() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        camera.stop();
        // Never `NotFeeding`: the stop itself left nothing to resend.
        nothing_to_resend(&mut camera, &observer);
        camera.start().unwrap();
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn a_start_while_feeding_keeps_the_frame_resendable() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        camera.start().unwrap();
        assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
        assert_eq!(observer.record(1).unwrap().bytes, filled(3));
    }

    #[test]
    fn a_device_that_went_then_a_new_feed_leaves_nothing_to_resend() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        let driver = camera.driver();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        // A start while the driver is gone drops the feed without `stop`.
        driver.set_present(false);
        assert_eq!(camera.start(), Err(ABSENT));
        driver.set_present(true);
        camera.start().unwrap();
        assert!(camera.is_feeding());
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn a_start_that_rests_leaves_nothing_to_resend() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        let driver = camera.driver();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        driver.set_present(false);
        driver.set_resting(true);
        camera.start().unwrap();
        driver.set_present(true);
        driver.set_resting(false);
        camera.start().unwrap();
        assert!(camera.is_feeding());
        nothing_to_resend(&mut camera, &observer);
    }

    #[test]
    fn the_fake_records_a_resend_under_the_last_policy() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        take(&mut camera, &mut shot(4, PolicyOutput::Neutral));
        assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
        let resent = observer.record(2).unwrap();
        assert_eq!(resent.policy, PolicyOutput::Neutral);
        assert_eq!(resent.fallback, Some(Fallback::NeutralPolicy));
        assert_eq!(resent.bytes, observer.record(1).unwrap().bytes);
        assert_eq!(observer.was_resent(2), Some(true));
        assert_eq!(observer.was_resent(3), None);
    }

    #[test]
    fn the_observer_is_send_and_clone() {
        fn assert_shared<T: Send + Sync + Clone>() {}
        assert_shared::<SentObserver>();
    }

    #[test]
    fn fakes_and_signals_are_send() {
        fn assert_send<T: Send>() {}
        fn assert_shared<T: Send + Sync + Clone>() {}
        assert_send::<FakeCamera>();
        assert_send::<FakeUsageMonitor>();
        assert_shared::<Signals>();
        assert_shared::<FakeReader>();
        assert_shared::<FakeDriver>();
    }

    // --- the send switch -------------------------------------------------

    const E_RETRY: StageError = StageError {
        stage: garim_core::Stage::Output,
        recovery: garim_core::Recovery::Retry,
    };

    #[test]
    fn a_send_fails_while_the_switch_is_set() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.driver().set_send_fails(Some(E_RETRY));
        for value in 1..=2 {
            let mut frame = shot(value, PolicyOutput::NoPerson);
            assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
        }
        assert!(camera.sent().is_empty());

        let mut camera = ringed(4);
        let observer = camera.observer();
        take(&mut camera, &mut shot(1, PolicyOutput::NoPerson));
        camera.driver().set_send_fails(Some(E_RETRY));
        let mut frame = shot(2, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
        assert_eq!(camera.reader().snapshot(), filled(1));
        assert_eq!(observer.sent(), 1);
        assert_eq!(observer.record(1), None);
        // Clearing the switch sends again at once.
        camera.driver().set_send_fails(None);
        let mut frame = shot(3, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Ok(SendOutcome::Sent));
        assert_eq!(observer.record(1).unwrap().bytes, filled(3));
        // The error is the one given last.
        camera.driver().set_send_fails(Some(E_RETRY));
        camera.driver().set_send_fails(Some(ERROR));
        let mut frame = shot(4, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(ERROR));
    }

    #[test]
    fn the_switch_outlives_a_stop_and_a_start() {
        let mut camera = camera();
        let driver = camera.driver();
        camera.start().unwrap();
        driver.set_send_fails(Some(E_RETRY));
        camera.stop();
        camera.start().unwrap();
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
    }

    #[test]
    fn no_room_still_drops_under_the_switch() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.set_room(false);
        camera.driver().set_send_fails(Some(E_RETRY));
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Ok(SendOutcome::Dropped));
        camera.set_room(true);
        assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
    }

    #[test]
    fn an_absent_driver_still_answers_absent_under_the_switch() {
        let mut camera = camera();
        camera.start().unwrap();
        let driver = camera.driver();
        driver.set_present(false);
        driver.set_send_fails(Some(E_RETRY));
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(ABSENT));
        assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
    }

    #[test]
    fn the_one_shot_send_failure_comes_first() {
        let mut camera = camera();
        camera.start().unwrap();
        camera.fail_next_send(ERROR);
        camera.driver().set_send_fails(Some(E_RETRY));
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(ERROR));
        assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
        camera.driver().set_send_fails(None);
        assert_eq!(try_take(&mut camera, &mut frame), Ok(SendOutcome::Sent));
    }

    #[test]
    fn a_camera_that_is_not_fed_answers_not_feeding_under_the_switch() {
        let mut camera = camera();
        camera.driver().set_send_fails(Some(E_RETRY));
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(
            try_take(&mut camera, &mut frame),
            Ok(SendOutcome::NotFeeding)
        );
    }

    #[test]
    fn a_resend_fails_under_the_switch() {
        let mut camera = ringed(4);
        let observer = camera.observer();
        let driver = camera.driver();
        take(&mut camera, &mut shot(3, PolicyOutput::NoPerson));
        driver.set_send_fails(Some(E_RETRY));
        assert_eq!(camera.resend(), Err(E_RETRY));
        assert_eq!(observer.sent(), 1);
        assert_eq!(observer.was_resent(1), None);
        nothing_to_resend(&mut camera, &observer);
        driver.set_send_fails(None);
        take(&mut camera, &mut shot(4, PolicyOutput::NoPerson));
        camera.answer_next_resend(SendOutcome::NotFeeding);
        driver.set_send_fails(Some(E_RETRY));
        assert_eq!(camera.resend(), Ok(SendOutcome::NotFeeding));
        assert_eq!(observer.sent(), 2);
    }

    #[test]
    fn a_failing_send_leaves_the_camera_fed() {
        let mut camera = camera();
        let driver = camera.driver();
        camera.start().unwrap();
        camera.set_session(SessionState::Owner);
        driver.set_send_fails(Some(E_RETRY));
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
        assert!(camera.is_feeding());
        assert_eq!(camera.start(), Ok(()));
        assert_eq!(driver.start_tries(), 1);
        assert_eq!(camera.signals().session(), SessionState::Owner);
    }

    #[test]
    fn a_start_is_not_failed_by_the_send_switch() {
        let mut camera = camera();
        let driver = camera.driver();
        driver.set_send_fails(Some(E_RETRY));
        let tries = driver.start_tries();
        assert_eq!(camera.start(), Ok(()));
        assert!(camera.is_feeding());
        assert_eq!(driver.start_tries(), tries + 1);
        let mut frame = shot(1, PolicyOutput::NoPerson);
        assert_eq!(try_take(&mut camera, &mut frame), Err(E_RETRY));
    }

    #[test]
    fn the_reader_watch_is_send_and_sync() {
        fn assert<T: Send + Sync>() {}
        assert::<ReaderWatch>();
    }

    #[test]
    fn the_fake_watch_reports_what_it_is_set_to() {
        let (watch, readers) = reader_watch();
        assert_eq!(watch.readers(), ReaderCount::Unknown);
        for count in [
            ReaderCount::Known(0),
            ReaderCount::Known(3),
            ReaderCount::Unknown,
        ] {
            readers.set(count);
            assert_eq!(watch.readers(), count);
        }
    }
}
