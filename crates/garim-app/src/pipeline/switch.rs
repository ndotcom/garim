// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's switch from the landscape model to the
//! multiclass model (ADR-0028, amendment of 2026-12-14): the effect starts
//! on the landscape model and switches when a preparation of the
//! multiclass one, made on a thread of its own, is ready.
//!
//! Per source there is one [`Preparing`] mark: one preparation at a time,
//! taken and cleared by the worker that prepares. Per loop there are
//! [`Flags`] (what the inference thread reads and writes, lock-free) and a
//! [`PreparedSlot`] (where the worker puts a ready segmenter and the matte
//! thread takes it). Nothing here is a static: an old loop's leftover
//! thread can only touch its own loop's state.
//!
//! The worker, `garim-matte-prepare`, waits with `park_timeout` and wakes
//! every [`PREPARE_POLL`] (100 ms) for the life of its loop while the
//! source's choice still allows the multiclass model, because the fill
//! rule can ask again (at each opening of the effect, and after a
//! multiclass failure): ten wakes a second that read three atomics, only
//! while a loop runs; it ends with its loop's stop, and at once after a
//! fall-back, after which nothing can ask again in the process. A lost
//! wake costs at most one poll, never a thread.
//!
//! Logs carry a duration and the kind only: no path, nothing of a frame.

use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

use garim_core::StageError;
use garim_vision::SegmenterKind;

use super::SegmenterChoice;

/// How often the worker re-reads its flags while it waits.
pub(super) const PREPARE_POLL: Duration = Duration::from_millis(100);

/// Per source: one preparation of the multiclass model at a time.
#[derive(Debug, Default)]
pub struct Preparing(AtomicBool);

impl Preparing {
    /// No preparation in flight.
    #[must_use]
    pub fn new() -> Self {
        Preparing(AtomicBool::new(false))
    }

    /// Takes the mark, when no preparation is in flight: the returned
    /// guard clears it when it drops, by any route (a panic included).
    pub(super) fn try_begin(&self) -> Option<InFlight<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| InFlight(self))
    }

    /// Whether a preparation of this source is in flight.
    pub(super) fn in_flight(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// A preparation in flight; clears the source's mark when dropped.
pub(super) struct InFlight<'a>(&'a Preparing);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.0.store(false, Ordering::Release);
    }
}

/// Per loop, no type parameter: what the inference thread reads and
/// writes, and what the worker and the matte thread mirror into it. Each
/// flag is a hint re-checked where it matters (`put` re-reads `wanted` and
/// `closed` under the slot's lock); writes are `Release`, reads `Acquire`.
#[derive(Debug)]
pub(super) struct Flags {
    /// Mirror of the slot's ready segmenter; written only under its lock.
    waits: AtomicBool,
    /// Mirror of the slot's close; written only under its lock.
    closed: AtomicBool,
    /// The effect is on in this loop.
    wanted: AtomicBool,
    /// An ask the worker has not dealt with.
    asked: AtomicBool,
    /// A preparation of this loop failed.
    failed: AtomicBool,
    stop: AtomicBool,
    /// The loop's worker; unset: this loop never asks.
    worker: OnceLock<Thread>,
    preparing: Arc<Preparing>,
    /// The source's choice: the worker ends once it no longer allows the
    /// multiclass model.
    choice: Arc<SegmenterChoice>,
    /// Asks made. One relaxed add per ask (not per frame); read only by
    /// the fill rule's tests, kept in every build because the repository
    /// marks no field or statement as test-only (`repo_conventions.rs`).
    asks: std::sync::atomic::AtomicU32,
}

impl Flags {
    pub(super) fn new(preparing: Arc<Preparing>, choice: Arc<SegmenterChoice>) -> Flags {
        Flags {
            waits: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            wanted: AtomicBool::new(false),
            asked: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            worker: OnceLock::new(),
            preparing,
            choice,
            asks: std::sync::atomic::AtomicU32::new(0),
        }
    }

    /// The inference thread: the effect is on (or off) in this loop.
    pub(super) fn set_wanted(&self, wanted: bool) {
        self.wanted.store(wanted, Ordering::Release);
    }

    pub(super) fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Acquire)
    }

    /// The fill rule's conditions that this loop's state holds: a worker,
    /// no result waiting, the slot open, no ask out, no failure, and no
    /// preparation of this source in flight. `asked` is read before
    /// `waits`, so that a worker's turn ending between the reads cannot
    /// pass for "nothing waits, nothing asked".
    pub(super) fn may_ask(&self) -> bool {
        // The worker's turn stores `waits` (a put), releases the source's
        // mark and clears `asked`, in that order, so a cleared `asked`
        // read here means the put is already visible. Read the other way
        // round, a turn that ends between the two reads looks like
        // "nothing waits, nothing asked" and a second preparation is
        // asked for a slot that is full.
        self.worker.get().is_some()
            && !self.asked()
            && !self.waits()
            && !self.closed.load(Ordering::Acquire)
            && !self.failed()
            && !self.preparing.in_flight()
    }

    /// Asks the worker to prepare: once per ask, no lock, no allocation.
    pub(super) fn ask(&self) {
        self.asked.store(true, Ordering::Release);
        self.asks.fetch_add(1, Ordering::Relaxed);
        if let Some(worker) = self.worker.get() {
            worker.unpark();
        }
    }

    pub(super) fn asked(&self) -> bool {
        self.asked.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn clear_asked(&self) {
        self.asked.store(false, Ordering::Release);
    }

    #[cfg(test)]
    pub(super) fn asks(&self) -> u32 {
        self.asks.load(Ordering::Relaxed)
    }

    /// The source's mark, for the stage's tests.
    #[cfg(test)]
    pub(super) fn preparing(&self) -> &Preparing {
        &self.preparing
    }

    /// A segmenter waits in the slot.
    pub(super) fn waits(&self) -> bool {
        self.waits.load(Ordering::Acquire)
    }

    pub(super) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub(super) fn set_failed(&self) {
        self.failed.store(true, Ordering::Release);
    }

    /// The loop stops: the worker ends at its next wake.
    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.get() {
            worker.unpark();
        }
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Publishes the loop's worker; without it the loop never asks.
    pub(super) fn set_worker(&self, worker: Thread) {
        let _ = self.worker.set(worker);
    }
}

/// Per loop: where the worker puts a ready multiclass segmenter and the
/// matte thread takes it. Named so it is not taken for `Shared.slot`.
pub(super) struct PreparedSlot<S> {
    pub(super) inner: Mutex<SlotInner<S>>,
    pub(super) flags: Arc<Flags>,
}

pub(super) struct SlotInner<S> {
    ready: Option<S>,
    /// When the worker began the turn that made `ready`: the ask, as near
    /// as the worker knows it; for the switch's log line only.
    since: Option<Instant>,
    closed: bool,
}

impl<S> PreparedSlot<S> {
    /// An empty, open slot. Locks its mutex once, so that Apple systems box
    /// the primitive here and not on the matte thread when its first lock
    /// of the slot comes before any put (a "drop everything" or its end; a
    /// take always follows the worker's put, which made it).
    pub(super) fn new(flags: Arc<Flags>) -> PreparedSlot<S> {
        let slot = PreparedSlot {
            inner: Mutex::new(SlotInner {
                ready: None,
                since: None,
                closed: false,
            }),
            flags,
        };
        drop(super::lock(&slot.inner));
        slot
    }

    /// The ready segmenter, if any; the mark is cleared. For tests: the
    /// matte thread takes with [`PreparedSlot::take_timed`].
    #[cfg(test)]
    pub(super) fn take(&self) -> Option<S> {
        self.take_timed().map(|(ready, _)| ready)
    }

    /// The matte thread: the ready segmenter, if any, with the time since
    /// the worker began the turn that made it (not since the ask: the ask
    /// is the inference thread's), for the switch's log line; the mark is
    /// cleared. Every put stores its turn's
    /// start, so the zero fallback is never taken.
    pub(super) fn take_timed(&self) -> Option<(S, Duration)> {
        let mut inner = super::lock(&self.inner);
        let ready = inner.ready.take();
        let since = inner.since.take();
        self.flags.waits.store(false, Ordering::Release);
        drop(inner);
        ready.map(|ready| (ready, since.map_or(Duration::ZERO, |since| since.elapsed())))
    }

    /// Drops what waits, after the lock, whatever is wanted: for tests that
    /// need a slot found empty with the effect on. The matte thread's drop
    /// at "drop everything" is [`PreparedSlot::empty_unless_wanted`].
    #[cfg(test)]
    pub(super) fn empty(&self) {
        let dropped = self.take();
        dropped_after(dropped);
    }

    /// The matte thread, at "drop everything": drops what waits, after the
    /// lock, unless the effect is wanted and the source's choice still
    /// allows the multiclass model. Then what waits is the one model the
    /// period that has begun again will take, and it is kept with its
    /// mark. Both are read under the slot's lock, as the worker's put
    /// reads `wanted`, so a put and this decision never interleave.
    pub(super) fn empty_unless_wanted(&self) {
        let mut inner = super::lock(&self.inner);
        let keep = self.flags.wanted() && self.flags.choice.kind() == SegmenterKind::Multiclass;
        let dropped = if keep {
            None
        } else {
            inner.since = None;
            self.flags.waits.store(false, Ordering::Release);
            inner.ready.take()
        };
        drop(inner);
        dropped_after(dropped);
    }

    /// The matte thread, at its end: empties the slot and refuses every
    /// later put.
    pub(super) fn close(&self) {
        let mut inner = super::lock(&self.inner);
        let dropped = inner.ready.take();
        inner.closed = true;
        self.flags.waits.store(false, Ordering::Release);
        self.flags.closed.store(true, Ordering::Release);
        drop(inner);
        dropped_after(dropped);
    }

    /// [`PreparedSlot::put_since`] with the turn begun now, for tests.
    #[cfg(test)]
    pub(super) fn put(&self, segmenter: S) {
        self.put_since(segmenter, Instant::now());
    }

    /// The worker: keeps `segmenter` while the effect is wanted and the
    /// slot open, with when the worker's turn began; otherwise drops it,
    /// after the lock, on this thread.
    fn put_since(&self, segmenter: S, since: Instant) {
        let mut inner = super::lock(&self.inner);
        let refused = if self.flags.wanted() && !inner.closed {
            inner.ready = Some(segmenter);
            inner.since = Some(since);
            self.flags.waits.store(true, Ordering::Release);
            None
        } else {
            Some(segmenter)
        };
        drop(inner);
        dropped_after(refused);
    }
}

/// Drops a multiclass segmenter, with one line that carries how long the
/// drop took and the kind: one nobody will run (refused, emptied, closed),
/// and one the matte thread lets go (`matte.rs`'s `dropped`).
pub(super) fn dropped_after<S>(segmenter: Option<S>) {
    if let Some(segmenter) = segmenter {
        let began = Instant::now();
        drop(segmenter);
        let drop_ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
        tracing::info!(
            drop_ms,
            kind = "multiclass",
            "a multiclass session was dropped"
        );
    }
}

/// Clears "asked" when the worker's turn ends, by any route.
pub(super) struct ClearAsked<'a>(pub(super) &'a Flags);

impl Drop for ClearAsked<'_> {
    fn drop(&mut self) {
        self.0.asked.store(false, Ordering::Release);
    }
}

/// The worker's wait: true at an ask; false when the loop stops or the
/// source's choice no longer allows the multiclass model. Re-reads the
/// flags at every wake and at least every `poll`.
pub(super) fn wait_for_turn(flags: &Flags, poll: Duration) -> bool {
    loop {
        if flags.stopping() || flags.choice.kind() != SegmenterKind::Multiclass {
            return false;
        }
        if flags.asked() {
            return true;
        }
        std::thread::park_timeout(poll);
    }
}

/// The worker's loop: at each ask, prepares under the source's mark (or,
/// if another loop's preparation is in flight, clears its ask; the fill
/// rule asks again later), and puts the result or marks the failure.
pub(super) fn prepare_loop<S>(
    slot: Arc<PreparedSlot<S>>,
    mut prepare: impl FnMut() -> Result<S, StageError>,
) {
    let flags = Arc::clone(&slot.flags);
    while wait_for_turn(&flags, PREPARE_POLL) {
        let _asked = ClearAsked(&flags);
        if let Some(_in_flight) = flags.preparing.try_begin() {
            let began = Instant::now();
            match super::catch(&mut prepare) {
                Some(Ok(segmenter)) => slot.put_since(segmenter, began),
                Some(Err(_)) | None => flags.set_failed(),
            }
        }
    }
}

/// What [`super::Pipeline::start`] is given for the background effect's
/// segmenter beside its factory: the run's choice, and, where the
/// multiclass model may be used, the preparation that builds it on a
/// thread of its own with the source's [`Preparing`].
pub struct SegmenterSide<S, P> {
    pub(super) choice: Arc<SegmenterChoice>,
    pub(super) preparation: Option<(Arc<Preparing>, P)>,
    kind: PhantomData<fn() -> S>,
}

impl<S, P> SegmenterSide<S, P> {
    /// The run's `choice` with `prepare`, which builds the multiclass
    /// segmenter on the loop's preparation thread, under `preparing`;
    /// `prepare: None` is a loop with no such thread (the loop never
    /// asks), so a caller that may or may not have one passes one type.
    pub fn with_preparation(
        choice: Arc<SegmenterChoice>,
        preparing: Arc<Preparing>,
        prepare: Option<P>,
    ) -> Self
    where
        P: FnMut() -> Result<S, StageError> + Send + 'static,
        S: Send,
    {
        SegmenterSide {
            choice,
            preparation: prepare.map(|prepare| (preparing, prepare)),
            kind: PhantomData,
        }
    }
}

impl<S> SegmenterSide<S, fn() -> Result<S, StageError>> {
    /// The run's `choice` with no preparation: the loop never asks for
    /// the multiclass model.
    pub fn landscape_only(choice: Arc<SegmenterChoice>) -> Self {
        SegmenterSide {
            choice,
            preparation: None,
            kind: PhantomData,
        }
    }
}

impl<S> From<Arc<SegmenterChoice>> for SegmenterSide<S, fn() -> Result<S, StageError>> {
    fn from(choice: Arc<SegmenterChoice>) -> Self {
        SegmenterSide::landscape_only(choice)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;

    use garim_core::{Recovery, Stage, StageError};
    use garim_vision::SegmenterKind;

    use super::*;
    use crate::pipeline::SegmenterChoice;

    /// A bound for a test's wait on another thread: never reached when the
    /// code is right.
    const BOUND: Duration = Duration::from_secs(10);

    const FAILED: StageError = StageError {
        stage: Stage::Segment,
        recovery: Recovery::Fatal,
    };

    fn flags_of(preparing: &Arc<Preparing>, kind: SegmenterKind) -> Arc<Flags> {
        Arc::new(Flags::new(
            Arc::clone(preparing),
            Arc::new(SegmenterChoice::new(kind)),
        ))
    }

    fn slot() -> Arc<PreparedSlot<u32>> {
        let flags = flags_of(&Arc::new(Preparing::new()), SegmenterKind::Multiclass);
        Arc::new(PreparedSlot::new(flags))
    }

    #[test]
    fn a_put_is_kept_only_while_wanted_and_open() {
        let slot = slot();
        slot.put(1);
        assert!(!slot.flags.waits(), "not wanted: dropped");
        assert_eq!(slot.take(), None);
        slot.flags.set_wanted(true);
        slot.put(2);
        assert!(slot.flags.waits());
        assert_eq!(slot.take(), Some(2));
        slot.flags.set_wanted(false);
        slot.put(3);
        assert_eq!(slot.take(), None, "wanted no more: dropped");
    }

    #[test]
    fn a_take_and_an_emptying_clear_the_waits_mark() {
        let slot = slot();
        slot.flags.set_wanted(true);
        slot.put(1);
        assert_eq!(slot.take(), Some(1));
        assert!(!slot.flags.waits(), "after a take");
        slot.put(2);
        assert!(slot.flags.waits());
        slot.empty();
        assert!(!slot.flags.waits(), "after an emptying");
        assert_eq!(slot.take(), None);
        assert!(!slot.flags.waits(), "after a take of nothing");
    }

    #[test]
    fn empty_unless_wanted_keeps_what_waits_while_wanted_and_multiclass_allowed() {
        let slot = slot();
        slot.flags.set_wanted(true);
        slot.put(1);
        slot.empty_unless_wanted();
        assert!(slot.flags.waits(), "kept with its mark");
        assert_eq!(slot.take(), Some(1));
    }

    #[test]
    fn empty_unless_wanted_empties_when_the_effect_is_off() {
        let flags = flags_of(&Arc::new(Preparing::new()), SegmenterKind::Multiclass);
        let slot = PreparedSlot::new(flags);
        let session = Arc::new(());
        slot.flags.set_wanted(true);
        slot.put(Arc::clone(&session));
        slot.flags.set_wanted(false);
        slot.empty_unless_wanted();
        assert!(!slot.flags.waits());
        assert_eq!(Arc::strong_count(&session), 1, "the session was dropped");
        assert!(slot.take().is_none());
    }

    /// A fall-back's drop: the choice no longer allows the multiclass
    /// model, so what waits is dropped though the effect is wanted.
    #[test]
    fn empty_unless_wanted_empties_when_the_choice_fell_back() {
        let choice = Arc::new(SegmenterChoice::new(SegmenterKind::Multiclass));
        let flags = Arc::new(Flags::new(Arc::new(Preparing::new()), Arc::clone(&choice)));
        let slot = PreparedSlot::new(flags);
        slot.flags.set_wanted(true);
        slot.put(1_u32);
        choice.fall_back();
        slot.empty_unless_wanted();
        assert!(!slot.flags.waits());
        assert_eq!(slot.take(), None);
    }

    /// `empty` drops what waits whatever is wanted: the inference stage's
    /// tests use it to stand for a drop in between.
    #[test]
    fn empty_keeps_emptying_whatever_is_wanted() {
        let slot = slot();
        slot.flags.set_wanted(true);
        slot.put(1);
        slot.empty();
        assert!(!slot.flags.waits());
        assert_eq!(slot.take(), None);
    }

    #[test]
    fn a_closed_slot_refuses_a_put_and_says_closed() {
        let slot = slot();
        // With a worker, `closed` is what makes `may_ask` false below.
        slot.flags.set_worker(std::thread::current());
        slot.flags.set_wanted(true);
        slot.put(1);
        slot.close();
        assert!(!slot.flags.waits(), "the close empties");
        assert_eq!(slot.take(), None);
        slot.put(2);
        assert_eq!(slot.take(), None, "refused after the close");
        assert!(!slot.flags.may_ask(), "a closed loop never asks");
    }

    /// One loop's worker and its slot, and a channel the scripted
    /// preparation reports to and is released through.
    struct Worker {
        slot: Arc<PreparedSlot<u32>>,
        handle: std::thread::JoinHandle<()>,
    }

    /// Starts `prepare_loop` for a loop of `preparing` with `prepare`, and
    /// publishes the thread as that loop's worker.
    fn worker(
        preparing: &Arc<Preparing>,
        prepare: impl FnMut() -> Result<u32, StageError> + Send + 'static,
    ) -> Worker {
        let slot = Arc::new(PreparedSlot::new(flags_of(
            preparing,
            SegmenterKind::Multiclass,
        )));
        slot.flags.set_wanted(true);
        let shared = Arc::clone(&slot);
        let handle = std::thread::spawn(move || prepare_loop(shared, prepare));
        slot.flags.set_worker(handle.thread().clone());
        Worker { slot, handle }
    }

    impl Worker {
        /// Stops the worker and waits, bounded, for its end.
        fn end(self) {
            self.slot.flags.stop();
            let (done, ended) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = done.send(self.handle.join().is_ok());
            });
            assert_eq!(ended.recv_timeout(BOUND), Ok(true), "the worker ended");
        }
    }

    /// What a scripted preparation tells the test: it began, and it
    /// returned (the worker then puts its result or marks the failure).
    #[derive(Debug, PartialEq)]
    enum Told {
        Began,
        Returned,
    }

    /// While one loop's preparation is held, another loop of the same
    /// source is asked: its worker prepares nothing and clears its ask;
    /// after the release the next ask prepares.
    #[test]
    fn one_preparation_at_a_time_per_source() {
        let preparing = Arc::new(Preparing::new());
        let (told, first_says) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let first = worker(&preparing, move || {
            let _ = told.send(Told::Began);
            let _ = held.recv_timeout(BOUND);
            let _ = told.send(Told::Returned);
            Ok(1)
        });
        first.slot.flags.ask();
        assert_eq!(first_says.recv_timeout(BOUND), Ok(Told::Began));
        assert!(preparing.in_flight());
        let (told, second_says) = mpsc::channel();
        let second = worker(&preparing, move || {
            let _ = told.send(Told::Began);
            Ok(2)
        });
        assert!(!second.slot.flags.may_ask(), "in flight elsewhere: no ask");
        second.slot.flags.ask();
        until_the_product_says("the second worker cleared its ask", || {
            !second.slot.flags.asked()
        });
        assert!(second_says.try_recv().is_err(), "nothing prepared");
        release.send(()).unwrap();
        assert_eq!(first_says.recv_timeout(BOUND), Ok(Told::Returned));
        until_the_product_says("the first result waits", || first.slot.flags.waits());
        // The turn's mark is cleared after its put: it may lag the wait mark.
        until_the_product_says("the first turn ended", || !preparing.in_flight());
        assert!(second.slot.flags.may_ask());
        second.slot.flags.ask();
        assert_eq!(second_says.recv_timeout(BOUND), Ok(Told::Began));
        until_the_product_says("the second result waits", || second.slot.flags.waits());
        assert_eq!(second.slot.take(), Some(2));
        first.end();
        second.end();
    }

    /// The one bounded poll of these tests, for the product's own state
    /// that has no place to signal from (a flag the worker clears or sets
    /// after the scripted preparation has returned): re-reads `holds` until
    /// it is true or [`BOUND`] has passed, in steps of a channel's timeout,
    /// as the harness's `Probe::wait` bounds its waits. Where a scripted
    /// side can signal, the tests wait on its channel instead.
    fn until_the_product_says(what: &str, holds: impl Fn() -> bool) {
        let (_keep, never) = mpsc::channel::<()>();
        let step = Duration::from_millis(5);
        let mut waited = Duration::ZERO;
        while !holds() {
            assert!(waited < BOUND, "never: {what}");
            let _ = never.recv_timeout(step);
            waited += step;
        }
    }

    #[test]
    fn the_in_flight_mark_is_cleared_when_the_preparation_panics() {
        let preparing = Arc::new(Preparing::new());
        let (told, says) = mpsc::channel();
        let w = worker(&preparing, move || {
            let _ = told.send(Told::Began);
            panic!("a scripted panic")
        });
        w.slot.flags.ask();
        assert_eq!(says.recv_timeout(BOUND), Ok(Told::Began));
        until_the_product_says("the failure is marked", || w.slot.flags.failed());
        assert!(!preparing.in_flight());
        assert!(!w.slot.flags.asked());
        w.end();
    }

    /// The guard that clears "asked" runs on every way out of a turn, a
    /// panic outside the preparation's own catch included.
    #[test]
    fn asked_is_cleared_when_the_turn_panics_outside_the_catch() {
        let flags = flags_of(&Arc::new(Preparing::new()), SegmenterKind::Multiclass);
        flags.asked.store(true, Ordering::SeqCst);
        let shared = Arc::clone(&flags);
        let ended = std::thread::spawn(move || {
            let _asked = ClearAsked(&shared);
            panic!("outside the catch");
        })
        .join();
        assert!(ended.is_err(), "premise: it panicked");
        assert!(!flags.asked());
        let preparing = Arc::new(Preparing::new());
        let shared = Arc::clone(&preparing);
        let ended = std::thread::spawn(move || {
            let _in_flight = shared.try_begin();
            panic!("between the swap and the build");
        })
        .join();
        assert!(ended.is_err());
        assert!(!preparing.in_flight());
    }

    #[test]
    fn a_loop_without_a_worker_is_never_asked() {
        let slot = slot();
        slot.flags.set_wanted(true);
        assert!(!slot.flags.may_ask());
    }

    /// The matte thread's end closes its slot (`MatteDone`); a loop whose
    /// slot is closed is asked for nothing, worker or not. (The pipeline's
    /// harness cannot end a matte thread: its panics are caught.)
    #[test]
    fn a_dead_matte_thread_asks_for_no_preparation() {
        let slot = slot();
        slot.flags.set_worker(std::thread::current());
        slot.flags.set_wanted(true);
        assert!(slot.flags.may_ask(), "premise");
        slot.close();
        assert!(!slot.flags.may_ask());
    }

    /// A stop ends the worker. Whether it ends at once (by the `unpark`) or
    /// at the next poll is not pinned: either passes.
    #[test]
    fn a_stop_ends_the_worker() {
        let w = worker(&Arc::new(Preparing::new()), || Ok(1));
        w.end();
    }

    /// A stop stored without an `unpark` ends the wait at the next poll.
    /// This cannot fully tell `park` from `park_timeout`: a stop stored
    /// before the first park is seen either way.
    #[test]
    fn a_stop_seen_without_an_unpark_ends_the_wait() {
        let flags = flags_of(&Arc::new(Preparing::new()), SegmenterKind::Multiclass);
        let (done, ended) = mpsc::channel();
        let shared = Arc::clone(&flags);
        std::thread::spawn(move || {
            let _ = done.send(wait_for_turn(&shared, Duration::from_millis(5)));
        });
        flags.stop.store(true, Ordering::Release);
        assert_eq!(ended.recv_timeout(BOUND), Ok(false));
    }

    #[test]
    fn an_ask_after_the_worker_ended_leaves_nothing_in_flight() {
        let preparing = Arc::new(Preparing::new());
        let w = worker(&preparing, || Ok(1));
        let slot = Arc::clone(&w.slot);
        w.end();
        slot.flags.ask();
        assert!(!preparing.in_flight());
    }

    #[test]
    fn a_poisoned_slot_is_still_taken_emptied_and_closed() {
        let slot = slot();
        slot.flags.set_wanted(true);
        slot.put(1);
        let shared = Arc::clone(&slot);
        let poisoned = std::thread::spawn(move || {
            let _held = shared.inner.lock();
            panic!("poisons the slot");
        })
        .join();
        assert!(poisoned.is_err());
        assert!(slot.inner.is_poisoned(), "premise");
        assert_eq!(slot.take(), Some(1));
        slot.put(2);
        slot.empty();
        assert_eq!(slot.take(), None);
        slot.close();
        slot.put(3);
        assert_eq!(slot.take(), None);
    }

    /// After a fall-back nothing can ask again for the rest of the process:
    /// the worker sees it and ends.
    #[test]
    fn the_worker_ends_after_a_fall_back() {
        let w = worker(&Arc::new(Preparing::new()), || Ok(1));
        w.slot.flags.choice.fall_back();
        let (done, ended) = mpsc::channel();
        let handle = w.handle;
        std::thread::spawn(move || {
            let _ = done.send(handle.join().is_ok());
        });
        assert_eq!(ended.recv_timeout(BOUND), Ok(true));
    }

    /// A failed preparation sets the loop's mark and puts nothing.
    #[test]
    fn a_failed_preparation_marks_the_loop_and_puts_nothing() {
        let (told, says) = mpsc::channel();
        let w = worker(&Arc::new(Preparing::new()), move || {
            let _ = told.send(Told::Returned);
            Err(FAILED)
        });
        w.slot.flags.ask();
        assert_eq!(says.recv_timeout(BOUND), Ok(Told::Returned));
        until_the_product_says("the failure is marked", || w.slot.flags.failed());
        assert!(!w.slot.flags.waits());
        w.end();
    }
}
