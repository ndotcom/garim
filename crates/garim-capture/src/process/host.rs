// SPDX-License-Identifier: GPL-3.0-or-later
//! The host side of the capture process (ADR-0032): a
//! `Capture` whose camera is a child process, its state and its two rules,
//! and the ending that says `Ended` only when no process of the camera can
//! exist.
//!
//! One mutex guards a camera's state (`Shared`); a condvar on it is the
//! reader thread's wait when no child lives. RULE 1: that lock, and the
//! gate's, are never held across a wait, a start, a listing, a `put` or a
//! terminate. RULE 2: `closing` only ever goes from false to true. Every
//! lock is entered past a poison: a panic of the policy (a system's code)
//! inside a lock section must not stop an end or lose a child; the data
//! are flags and handles that a panic elsewhere does not leave half-done.
//! Where both are held, `Shared` is taken before the gate.
//!
//! Every way to wake the reader thread is [`Shared::poke`]: it sets
//! `asked` and then wakes both places the thread can wait, its child's
//! wake and the condvar.

use std::cell::Cell;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::gate::{Gate, Refused, Watch};
use super::policy::{Asked, ReopenPolicy};
use super::reader::{
    Awaited, Begun, Limiter, Live, ReaderThread, ask_to_open, await_opened, begin_child,
};
use super::records::{Record, device_chunks};
use super::ring::{Reader, words_for};
use super::seams::{Backend, Clock, Region, Waker};
use crate::capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, END_ASK_BOUND,
    END_FINAL_BOUND, EndState, Ending, Ends, Haste, How, OnArrival, Reopener,
};
use crate::handoff::{Closer, Counts, FrameReceiver, hand_off};

/// The slice of every wait on the reader thread: how late an end, or an
/// ask with no waker, is seen at worst.
pub(crate) const TURN: Duration = Duration::from_millis(100);
/// How long an end in haste waits for the children it terminated.
const LEAVING_FINAL_BOUND: Duration = Duration::from_secs(3);

fn capture_error(kind: CaptureErrorKind) -> StageError {
    StageError::capture(kind)
}

/// A camera system whose cameras each run in a child process started by
/// `B`; everything that opens no camera is `L`'s, the in-process system.
pub struct ProcessCapture<B: Backend, L: Capture> {
    backend: Arc<B>,
    listing: Arc<L>,
    clock: Clock,
    ready_bound: Duration,
    gate: Arc<Gate>,
    next_id: AtomicU64,
}

impl<B: Backend, L: Capture + Send + Sync + 'static> ProcessCapture<B, L> {
    /// The capture over `backend` and `listing`, reading `clock` (the
    /// policy's rules, the ready bound, the ring's time check) and waiting
    /// at most `ready_bound` for a child to say it opened (set by each
    /// backend: on Windows a start allowance plus the child's own open
    /// bound). A system makes one, once per process: its gate is the one
    /// child at a time.
    pub(crate) fn new(backend: B, listing: L, clock: Clock, ready_bound: Duration) -> Self {
        ProcessCapture {
            backend: Arc::new(backend),
            listing: Arc::new(listing),
            clock,
            ready_bound,
            gate: Arc::new(Gate::default()),
            next_id: AtomicU64::new(1),
        }
    }
}

impl<B: Backend, L: Capture + Send + Sync + 'static> Capture for ProcessCapture<B, L> {
    type Camera = ProcessCamera<B>;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        self.listing.devices()
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        self.listing.formats(device)
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        self.listing.default_device()
    }

    /// Starts a child for `device` and returns once it said it opened.
    ///
    /// Fails with `NotFound` for an id longer than 448 bytes, `Other` for
    /// a size no ring holds (an odd width) and for a child that ended or
    /// wrote what a child never writes, `ProcessNotStarted` while another
    /// child of this capture is alive or starting (after waiting up to
    /// [`END_FINAL_BOUND`] for one that was terminated) or when none could
    /// be started or asked, the child's own kind when its open failed, and
    /// `Timeout` past the ready bound. Every failure ends the child it
    /// started. The calling thread can be here for that wait, the
    /// backend's start and the ready bound.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(ProcessCamera<B>, Vec<FrameReceiver>), StageError> {
        self.open_while(device, request, &|| true)
    }

    /// As `open`, asking `wanted` before anything, after the gate's
    /// reservation and before the child is started, and at every look
    /// while it waits for the child's `Opened` (every [`TURN`] at most),
    /// and at every look of the backend's own start, where it has one;
    /// never after `Opened`. A no gives the open up with `Other`; a child
    /// already started is terminated and not waited for: its end is
    /// [`Capture::left_behind`]'s. The gate's own wait for a terminated
    /// child is not cut.
    fn open_while(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(ProcessCamera<B>, Vec<FrameReceiver>), StageError> {
        let (mut camera, reader, receivers) = self.unstarted_while(device, request, wanted)?;
        match reader.spawn() {
            Ok(thread) => {
                camera.thread = Some(thread);
                Ok((camera, receivers))
            }
            Err(_) => {
                // No reader thread: nothing else will end the child.
                drop(camera.shared.close());
                for watch in camera.alive() {
                    watch.terminate();
                }
                Err(capture_error(CaptureErrorKind::Other))
            }
        }
    }

    fn access_status(&self) -> Access {
        self.listing.access_status()
    }

    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        self.listing.request_access(on_answer)
    }

    fn reopener(&self, camera: &ProcessCamera<B>) -> Option<Reopener> {
        Some(reopener_of(&camera.shared, &self.clock))
    }

    fn on_arrival(&self, notify: OnArrival) {
        self.listing.on_arrival(notify);
    }

    /// Gate-wide: every child of this capture that has not exited, and a
    /// start in flight, so a live camera's child is in it too (the trait
    /// says when to ask). A failed or given-up open's child, a dropped
    /// camera's, and one a detached reader's reopen starts later are all
    /// awaited (ADR-0032, decision 2: nothing is said to be released while
    /// a capture process this Garim started is alive).
    fn left_behind(&self, now: Instant) -> Option<Box<dyn Ending>> {
        self.gate.occupied().then(|| {
            Box::new(LeftEnding {
                gate: Arc::clone(&self.gate),
                started: now,
            }) as Box<dyn Ending>
        })
    }
}

/// What [`Capture::left_behind`] returns: asks the gate afresh at every
/// look, never blocks and terminates nothing. It is asked only when no
/// camera of this capture is alive (the trait says so), so every child in
/// the gate then is one that a failed or given-up open, or a dropped
/// camera, let go of after terminating or asking it. How each
/// child ended is not known here: `How::Terminated` stands for any end.
struct LeftEnding {
    gate: Arc<Gate>,
    started: Instant,
}

impl Ending for LeftEnding {
    fn state(&mut self, now: Instant) -> EndState {
        if !self.gate.occupied() {
            return EndState::Ended(How::Terminated);
        }
        // An `Instant` too late to add the bound to has no bound that
        // passes: an overflow never says `NotEnded`. Not testable, as no
        // real `Instant` is that late.
        match self.started.checked_add(END_FINAL_BOUND) {
            Some(bound) if now >= bound => EndState::NotEnded,
            _ => EndState::Ending,
        }
    }
}

fn not_started() -> StageError {
    capture_error(CaptureErrorKind::ProcessNotStarted)
}

impl<B: Backend, L: Capture + Send + Sync + 'static> ProcessCapture<B, L> {
    /// `open` up to the reader thread, which is returned unstarted with a
    /// camera that has none yet: the child said `Opened`, and the camera's
    /// state holds it (so its guard is let go here). `open` starts the
    /// thread; a test runs its turns on its own thread instead.
    pub(crate) fn open_unstarted(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<Unstarted<B, L>, StageError> {
        self.unstarted_while(device, request, &|| true)
    }

    /// `open_unstarted`, asking `wanted` as `open_while` says. Once it said
    /// no it is not asked again, and every error from then on is `Other`
    /// (the caller knows why); other errors are as `open` says.
    fn unstarted_while(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
        wanted: &dyn Fn() -> bool,
    ) -> Result<Unstarted<B, L>, StageError> {
        let gave_up = Cell::new(false);
        let still = || {
            if gave_up.get() {
                return false;
            }
            let yes = wanted();
            gave_up.set(!yes);
            yes
        };
        // Asked on this thread with no lock of this capture held, as at
        // every ask below: `wanted` may take its caller's own lock, and it
        // is not `Send`, so it never goes to another thread.
        if !still() {
            return Err(capture_error(CaptureErrorKind::Other));
        }
        if device_chunks(device).is_none() {
            return Err(capture_error(CaptureErrorKind::NotFound));
        }
        if words_for(request.output_size).is_none() {
            return Err(capture_error(CaptureErrorKind::Other));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let reservation = self
            .gate
            .reserve_within(END_FINAL_BOUND, &self.clock)
            .map_err(|Refused| not_started())?;
        let mut policy = self.backend.policy(device, request.when_gone);
        let hook = policy.timeout_hook(Arc::clone(&self.clock));
        let (publisher, receivers) = hand_off(request.output_size, request.consumers, Some(hook))?;
        policy.attach(Counts::of(&publisher));
        let closer = publisher.closer();
        let asking = (request.output_size, request.fps);
        // Only the reservation is held here, no lock; its drop gives the
        // gate back, and no child has been started.
        if !still() {
            return Err(capture_error(CaptureErrorKind::Other));
        }
        // A no inside the start is the caller's own, so `Other`; a start
        // that failed by itself is `ProcessNotStarted` (ADR-0032).
        let begun = begin_child(
            &*self.backend,
            &self.clock,
            reservation,
            id,
            asking.0,
            &still,
        )
        .map_err(|_| {
            if gave_up.get() {
                capture_error(CaptureErrorKind::Other)
            } else {
                not_started()
            }
        })?;
        let Begun {
            mut live,
            mut sender,
            waker,
            guard,
            value,
        } = begun;
        live.index = 1;
        if !ask_to_open(&mut sender, value, device, asking) {
            return Err(not_started());
        }
        let mut limiter = Limiter::default();
        // Asked at each look of the wait, after the ring was read, so never
        // once `Opened` is there; the wait holds no lock of this capture.
        // On a no, `guard`'s drop is the one terminate, and the child's
        // exit is not waited for here (`left_behind` is the caller's).
        let closing = || !still();
        match self.await_first(&mut live, &mut *policy, &mut limiter, asking.0, &closing) {
            Ok(()) => {}
            Err(_) if gave_up.get() => return Err(capture_error(CaptureErrorKind::Other)),
            Err(error) => return Err(error),
        }
        let shared = Arc::new(Shared::new(State {
            closing: false,
            asked: false,
            sender: Some(sender),
            waker: Some(waker),
            watches: vec![Arc::clone(&live.child)],
            child_index: live.index,
            region: Some(Arc::clone(&live.region)),
            policy,
        }));
        guard.disarm();
        let reader = ReaderThread::new(
            Arc::clone(&shared),
            Arc::clone(&self.gate),
            id,
            Arc::clone(&self.backend),
            Arc::clone(&self.listing),
            Arc::clone(&self.clock),
            self.ready_bound,
            asking,
            publisher,
            live,
            limiter,
        );
        let camera = ProcessCamera {
            shared,
            gate: Arc::clone(&self.gate),
            id,
            size: asking.0,
            thread: None,
            closer,
        };
        Ok((camera, reader, receivers))
    }

    /// Waits for the first child's answer, or until `closing` says yes
    /// (`Other`); on any failure the caller's guard ends it.
    fn await_first(
        &self,
        live: &mut Live<B>,
        policy: &mut dyn ReopenPolicy,
        limiter: &mut Limiter,
        size: FrameSize,
        closing: &dyn Fn() -> bool,
    ) -> Result<(), StageError> {
        let backend = &*self.backend;
        let clock = &self.clock;
        let mut other = |record: Record| match record {
            // Nothing is published, an interruption's `Busy` included: no
            // stream exists yet, so no receiver holds anything to drop.
            Record::State { what } => {
                policy.state(what, clock());
            }
            Record::Log { code, numbers } => limiter.log(backend, code, numbers, clock()),
            _ => {}
        };
        match await_opened(live, clock, self.ready_bound, size, closing, &mut other) {
            Awaited::Opened => Ok(()),
            Awaited::Failed(kind) => Err(capture_error(kind)),
            Awaited::TimedOut => Err(capture_error(CaptureErrorKind::Timeout)),
            Awaited::Ended | Awaited::Malformed | Awaited::Closing => {
                Err(capture_error(CaptureErrorKind::Other))
            }
        }
    }
}

/// A camera's state, under its one lock.
pub(crate) struct State<B: Backend> {
    /// Set once, by the end or the camera's drop; never cleared.
    pub(crate) closing: bool,
    /// The reader thread has something to do; cleared only by it.
    pub(crate) asked: bool,
    /// The current child's; taking it is the ask to that child.
    pub(crate) sender: Option<B::Sender>,
    /// The current child's wake; `None` while no child is alive.
    pub(crate) waker: Option<Arc<dyn Waker>>,
    /// Every child this camera started that has not been seen exited.
    pub(crate) watches: Vec<Arc<Watch>>,
    /// The current child's number, for the ring's generation key.
    pub(crate) child_index: u64,
    /// The current child's region, for the counters; `None` with no child.
    pub(crate) region: Option<Arc<B::Region>>,
    pub(crate) policy: Box<dyn ReopenPolicy>,
}

/// A camera's state, the condvar the reader thread waits on with no
/// child, and the counts the camera reports.
pub(crate) struct Shared<B: Backend> {
    state: Mutex<State<B>>,
    pub(crate) turn: Condvar,
    /// Frames the reader thread dropped because every pool slot was held.
    pub(crate) pool_drops: AtomicU64,
    /// Waits the reader thread made with no child: the tests' count.
    #[cfg(test)]
    pub(crate) idle_waits: AtomicU64,
    /// Set as the reader thread returns: the tests' view of a thread they
    /// cannot join (a dropped camera's).
    #[cfg(test)]
    pub(crate) finished: (Mutex<bool>, Condvar),
}

impl<B: Backend> Shared<B> {
    fn new(state: State<B>) -> Shared<B> {
        Shared {
            state: Mutex::new(state),
            turn: Condvar::new(),
            pool_drops: AtomicU64::new(0),
            #[cfg(test)]
            idle_waits: AtomicU64::new(0),
            #[cfg(test)]
            finished: (Mutex::new(false), Condvar::new()),
        }
    }

    /// The state, past a poison (see the module's doc).
    pub(crate) fn lock(&self) -> MutexGuard<'_, State<B>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The one way to wake the reader thread.
    pub(crate) fn poke(&self) {
        let waker = {
            let mut state = self.lock();
            state.asked = true;
            state.waker.clone()
        };
        self.turn.notify_all();
        if let Some(waker) = waker {
            waker.ask();
        }
    }

    /// Marks the camera closing, tells the policy, and returns the current
    /// child's sender, whose drop (by the caller, outside the lock) is the
    /// ask to that child.
    fn close(&self) -> Option<B::Sender> {
        let mut state = self.lock();
        state.closing = true;
        state.policy.closing();
        state.sender.take()
    }

    /// Every child in `watches`, exited or not.
    fn every_watch(&self) -> Vec<Arc<Watch>> {
        self.lock().watches.clone()
    }

    /// The children in `watches` that have not exited.
    pub(crate) fn unexited(&self) -> Vec<Arc<Watch>> {
        let state = self.lock();
        state
            .watches
            .iter()
            .filter(|watch| !watch.has_exited())
            .map(Arc::clone)
            .collect()
    }
}

/// The reopen handle: both halves hold the camera weakly.
fn reopener_of<B: Backend>(shared: &Arc<Shared<B>>, clock: &Clock) -> Reopener {
    let (asking, reading) = (Arc::downgrade(shared), Arc::downgrade(shared));
    let (ask_clock, read_clock) = (Arc::clone(clock), Arc::clone(clock));
    Reopener {
        ask: Box::new(move |cause| {
            let Some(shared) = asking.upgrade() else {
                return;
            };
            let asked = {
                let mut state = shared.lock();
                if state.closing {
                    return;
                }
                state.policy.request(cause, ask_clock())
            };
            if asked == Asked::Act {
                shared.poke();
            }
        }),
        reopening: Arc::new(move || {
            reading.upgrade().is_some_and(|shared| {
                let state = shared.lock();
                !state.closing && state.policy.reopening(read_clock())
            })
        }),
    }
}

/// The counts a process camera reports for its diagnostics.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ProcessCounters {
    /// The current child's four ring counters, in the order of
    /// `ring::Counter`; zeros with no child.
    pub ring: [u64; 4],
    /// Frames the host dropped because every pool slot was held.
    pub pool_drops: u64,
}

/// An open camera whose device is held by a child process. Dropping it
/// does what an end in haste does and does not wait: the camera closes,
/// its child is asked and terminated, and its reader thread returns by
/// itself. After its end returned, or its drop, every `next_frame` call of
/// its receivers that begins gets `capture(Other)`, as with an in-process
/// camera.
pub struct ProcessCamera<B: Backend> {
    shared: Arc<Shared<B>>,
    gate: Arc<Gate>,
    id: u64,
    size: FrameSize,
    /// `None` once [`Ends::end`] took it (and for a camera whose reader
    /// runs on its test's thread).
    thread: Option<JoinHandle<()>>,
    /// The receivers' mailboxes, closed by the end and the drop on the
    /// caller's thread, as an in-process camera's end closes them by
    /// dropping its publisher: the reader thread, which owns this
    /// publisher, sees the close only at the top of its next turn and may
    /// still hand a frame over. After [`Ends::end`] returned, or the camera
    /// was dropped, every `next_frame` call that begins gets
    /// `capture(Other)`; a frame taken before is out of scope. A camera
    /// whose reader runs on its test's thread and is dropped without an
    /// end closes nothing.
    closer: Closer,
}

impl<B: Backend> ProcessCamera<B> {
    /// The current child's ring counters and the host's pool drops; never
    /// blocks on a reopen.
    pub fn counters(&self) -> ProcessCounters {
        let ring = {
            let state = self.shared.lock();
            state
                .region
                .as_ref()
                .and_then(|region| Reader::new(region.words(), self.size).map(|r| r.counters()))
                .unwrap_or_default()
        };
        ProcessCounters {
            ring,
            pool_drops: self.shared.pool_drops.load(Ordering::Relaxed),
        }
    }

    /// Every child of this camera still alive, in its state or the gate.
    fn alive(&self) -> Vec<Arc<Watch>> {
        alive_of(&self.shared, &self.gate, self.id)
    }
}

/// The children of camera `id` not yet exited: its state's, then the
/// gate's (asked after the state's lock is released, never nested), so a
/// child a panic kept out of the state still counts.
fn alive_of<B: Backend>(shared: &Shared<B>, gate: &Gate, id: u64) -> Vec<Arc<Watch>> {
    let mut alive = shared.unexited();
    for watch in gate.unexited_of(id) {
        if !alive.iter().any(|known| Arc::ptr_eq(known, &watch)) {
            alive.push(watch);
        }
    }
    alive
}

impl<B: Backend> Ends for ProcessCamera<B> {
    fn end(mut self: Box<Self>, haste: Haste, now: Instant) -> Box<dyn Ending> {
        let thread = self.thread.take();
        drop(self.shared.close());
        // Here as well as in `Drop`: with `thread` taken, the drop returns
        // at once.
        self.closer.close();
        self.shared.poke();
        Box::new(ProcessEnding {
            shared: Arc::clone(&self.shared),
            gate: Arc::clone(&self.gate),
            id: self.id,
            thread,
            started: now,
            haste,
            terminating: false,
            terminated_any: false,
            seen: Vec::new(),
        })
    }
}

impl<B: Backend> Drop for ProcessCamera<B> {
    fn drop(&mut self) {
        // After `end` the ending owns the rest.
        if self.thread.take().is_none() {
            return;
        }
        drop(self.shared.close());
        self.closer.close();
        self.shared.poke();
        for watch in self.alive() {
            watch.terminate();
        }
    }
}

impl<B: Backend> std::fmt::Debug for ProcessCamera<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessCamera")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

/// An end under way. `Ended` only once the reader thread has
/// finished (so no child can be started any more) and every child it
/// started has exited.
struct ProcessEnding<B: Backend> {
    shared: Arc<Shared<B>>,
    gate: Arc<Gate>,
    id: u64,
    /// Until it is found finished and joined.
    thread: Option<JoinHandle<()>>,
    started: Instant,
    haste: Haste,
    /// The terminating phase began (the ask bound passed, or in haste).
    terminating: bool,
    /// A child was alive when the terminating phase looked.
    terminated_any: bool,
    /// Every child this ending has seen, alive or in the camera's state:
    /// one the reader thread or a guard terminated during the end (and
    /// that exited before a look found it alive) still makes the end
    /// `Terminated`.
    seen: Vec<Arc<Watch>>,
}

impl<B: Backend> ProcessEnding<B> {
    /// Whether the reader thread has finished, joining it once; a panic of
    /// it is logged once and counts as finished (it starts no child any
    /// more, and a child it had started and not recorded was ended by its
    /// guard and is in the gate).
    fn thread_done(&mut self) -> bool {
        if let Some(thread) = self.thread.take_if(|thread| thread.is_finished())
            && thread.join().is_err()
        {
            tracing::error!("the capture process's reader thread panicked");
        }
        self.thread.is_none()
    }
}

impl<B: Backend> Ending for ProcessEnding<B> {
    fn state(&mut self, now: Instant) -> EndState {
        // Read before the children: a child recorded meanwhile is covered
        // by the thread not being done.
        let thread_done = self.thread_done();
        let alive = alive_of(&self.shared, &self.gate, self.id);
        for watch in alive.iter().chain(&self.shared.every_watch()) {
            if !self.seen.iter().any(|known| Arc::ptr_eq(known, watch)) {
                self.seen.push(Arc::clone(watch));
            }
        }
        let since = now.saturating_duration_since(self.started);
        if self.haste == Haste::Leaving || since >= END_ASK_BOUND {
            self.terminating = true;
        }
        if self.terminating && !alive.is_empty() {
            self.terminated_any = true;
            for watch in alive.iter().filter(|watch| !watch.was_terminated()) {
                watch.terminate();
            }
        }
        if thread_done && alive.is_empty() {
            let terminated = self.seen.iter().any(|watch| watch.was_terminated());
            let how = if self.terminated_any || terminated {
                How::Terminated
            } else {
                How::ByItself
            };
            return EndState::Ended(how);
        }
        let bound = match self.haste {
            Haste::Ordinary => END_FINAL_BOUND,
            Haste::Leaving => LEAVING_FINAL_BOUND,
        };
        if since >= bound {
            EndState::NotEnded
        } else {
            EndState::Ending
        }
    }
}

/// A camera opened with its reader thread not started, and its receivers.
pub(crate) type Unstarted<B, L> = (ProcessCamera<B>, ReaderThread<B, L>, Vec<FrameReceiver>);

/// The size and rate every child of a camera is asked for.
pub(crate) type Asking = (FrameSize, NonZeroU32);

#[cfg(test)]
mod tests;
