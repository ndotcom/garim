// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's matte thread and what it shares (ADR-0028): the
//! mailbox between the inference thread and the matte thread, the store of
//! the last four mattes the output thread composes with, and the matte made
//! from each run's probabilities.
//!
//! The mailbox holds at most one waiting input, and the newest replaces it.
//! Three input boxes rotate between the inference thread, the mailbox and
//! the matte thread by swapping, never by copying. An input that is
//! discarded (a failure, a close, a new capture generation, the switch-off
//! edge, a stop) is zeroed in the critical section that discards it, so no
//! camera picture stays in the waiting box longer than it may be run; the
//! waiting box holds nothing (all zero) whenever no input waits.
//!
//! One lock guards the mailbox; under it only moves, flags, counters and
//! that rare zeroing happen, and nothing that can panic. A poisoned lock is
//! never an `Err` and never a panic: the inference side enters through its
//! inner value and is told; the matte side stops.
//!
//! Every buffer is made in a constructor; nothing here allocates after it.
//! No buffer, weight or stamp is logged or printed.
//!
//! The matte thread reaches only a [`MatteLink`] (the mailbox, the store
//! and the loop's halt flags) and the loop's [`PreparedSlot`] (where a
//! prepared multiclass segmenter waits), never the loop's shared state, so a thread
//! left inside a hung build or run keeps no camera frame, plan or status of
//! a stopped loop alive. Its own input box is zeroed after every step,
//! outside the lock, so it holds no picture while it waits; its
//! probabilities and working mattes are zeroed on a drop, on a new capture
//! generation and after every failure.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LockResult, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use garim_core::{FrameStamp, Matte, Recovery, StageError};
use garim_vision::{SEGMENT_MAX_INPUT_LEN, SEGMENT_MAX_LEN, SegmenterKind};

use super::matte_plane::{blur_probabilities, close_then_erode, matte_alpha};
use super::switch::PreparedSlot;
use super::{Clock, Halt, Segment};
use crate::platform::{self, LoopThread};

/// Drops a segmenter the matte thread no longer runs: a multiclass one
/// through [`super::switch::dropped_after`], whose one line carries how
/// long the drop took and the kind (also the drop after a counted
/// multiclass `Restart` or `Panic`).
fn dropped<S: Segment>(segmenter: Option<S>) {
    match segmenter {
        Some(multiclass) if multiclass.kind() == SegmenterKind::Multiclass => {
            super::switch::dropped_after(Some(multiclass));
        }
        other => drop(other),
    }
}

/// The two kinds, in the order of every pair of mattes here: a kind's
/// matte is at its index in this list.
const KINDS: [SegmenterKind; 2] = [SegmenterKind::Landscape, SegmenterKind::Multiclass];

/// Whether the compositor draws a matte of `kind`'s size.
const fn composited(kind: SegmenterKind) -> bool {
    let sizes = garim_render::MATTE_SIZES;
    let mut i = 0;
    while i < sizes.len() {
        if sizes[i].0 == kind.width() && sizes[i].1 == kind.height() {
            return true;
        }
        i += 1;
    }
    false
}

// The compositor refuses a matte of any other size (`garim_render`'s
// `checked`), so each model's matte size must be one the compositor draws;
// a mismatch is a build error, not a runtime path.
const _: () = assert!(
    composited(KINDS[0]) && composited(KINDS[1]),
    "a segmenter's matte size is not one the compositor draws"
);

/// The index in a pair of mattes of `matte`'s size; `None` for a size of
/// neither kind.
fn size_index(matte: &Matte) -> Option<usize> {
    KINDS
        .iter()
        .position(|kind| kind.width() == matte.width() && kind.height() == matte.height())
}

/// The index of `kind`'s matte in a pair.
pub(super) fn kind_index(kind: SegmenterKind) -> usize {
    match kind {
        SegmenterKind::Landscape => 0,
        SegmenterKind::Multiclass => 1,
    }
}

/// Two empty mattes, one of each kind's size, in [`KINDS`]' order. `None`
/// only when one cannot be made.
pub(super) fn mattes() -> Option<[Matte; 2]> {
    let [first, second] = KINDS;
    Some([
        Matte::new(first.width(), first.height())?,
        Matte::new(second.width(), second.height())?,
    ])
}

/// The mailbox between the inference thread, which posts inputs and reads
/// reports, and the matte thread, which takes inputs and writes reports.
pub(super) struct Mailbox {
    mail: Mutex<Mail>,
    changed: Condvar,
    /// How many times [`Mailbox::section`] ran, for the test that the effect
    /// off takes no lock. Kept in every build (one relaxed add a section):
    /// the crate's log-line scan measures only whole items marked for tests.
    sections: AtomicU64,
}

struct Mail {
    /// The waiting input's stamp and kind; `None`: nothing waits and
    /// `waiting_box` is all zero.
    waiting: Option<Posted>,
    /// `SEGMENT_MAX_INPUT_LEN` values, made in [`Mailbox::new`].
    waiting_box: Box<[f32]>,
    /// The input the matte thread took and is building or running for.
    in_flight: Option<InFlight>,
    report: Report,
    stop: bool,
    drop_all: bool,
    /// Set on a new capture generation; consumed by the matte thread's
    /// wait, or with a `drop_all`.
    forget: bool,
    /// Moved only by the switch-off edge.
    switches: u64,
    /// The matte thread has ended, however.
    ended: bool,
}

impl Mail {
    /// Discards the waiting input. With none waiting the box is already all
    /// zero, so this is a check, not a write.
    fn discard(&mut self) {
        if self.waiting.take().is_some() {
            self.waiting_box.fill(0.0);
        }
    }
}

/// A posted input: its frame, and the kind it was filled for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Posted {
    stamp: FrameStamp,
    kind: SegmenterKind,
}

/// The input the matte thread took: its frame, the switch count then, the
/// kind it was filled for, and whether the matte thread held no segmenter
/// when it took it (so the step builds one).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct InFlight {
    pub(super) stamp: FrameStamp,
    pub(super) switches: u64,
    pub(super) kind: SegmenterKind,
    pub(super) build: bool,
}

/// What the matte thread reported since the inference thread last read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Report {
    /// A segmenter was built, at the input of this stamp.
    pub(super) built: Option<FrameStamp>,
    /// Runs that answered (saturating), by the kind that ran
    /// ([`kind_index`]): one unread report can hold both across a switch.
    pub(super) successes: [u32; 2],
    /// A multiclass input met an empty slot: no segmenter was ready.
    pub(super) not_ready: bool,
    /// A step that failed. While it is unread no input is taken.
    pub(super) failure: Option<Failure>,
}

/// A failed step, the input it was taken for, and that input's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) kind: FailureKind,
    pub(super) stamp: FrameStamp,
    pub(super) segmenter: SegmenterKind,
}

/// How a step failed: a run's `WaitForUser`/`WaitForDevice` is `Retry`; a
/// build's error or panic is `Build`; a panic in the run, in making the
/// matte or in the store's `put` is `Panic`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FailureKind {
    Retry,
    Restart,
    Fatal,
    Panic,
    Build,
}

/// What the matte thread is handed by [`Mailbox::next`], in this order of
/// precedence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Next {
    /// End the thread.
    Stop,
    /// Drop the segmenter and zero the probabilities and working mattes.
    DropAll,
    /// A new capture generation: zero the probabilities and working
    /// mattes, keep the segmenter.
    Forget,
    /// An input filled for `kind` is in the thread's own box;
    /// `store_count` is the store's count read in the same section, for
    /// [`MatteStore::put`].
    Input {
        stamp: FrameStamp,
        kind: SegmenterKind,
        store_count: u64,
    },
}

/// How a step taken by [`Mailbox::next`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Built,
    Ran,
    Failed(FailureKind),
    /// A multiclass input found no ready segmenter in the slot; what the
    /// thread holds is untouched.
    NotReady,
}

/// The inference thread's view of the mailbox inside one critical section.
pub(super) struct Desk<'a> {
    mail: MutexGuard<'a, Mail>,
    poisoned: bool,
    notify: bool,
}

impl Desk<'_> {
    /// The lock was poisoned (a thread panicked holding it); this section
    /// was entered through its inner value.
    pub(super) fn poisoned(&self) -> bool {
        self.poisoned
    }

    /// The matte thread has ended.
    pub(super) fn ended(&self) -> bool {
        self.mail.ended
    }

    /// The report written since the last read; clears it, which also
    /// releases an unread failure's hold on the next input.
    pub(super) fn take_report(&mut self) -> Report {
        std::mem::take(&mut self.mail.report)
    }

    /// The step the matte thread is building or running, if any.
    pub(super) fn in_flight(&self) -> Option<InFlight> {
        self.mail.in_flight
    }

    /// How many switch-off edges there have been.
    pub(super) fn switches(&self) -> u64 {
        self.mail.switches
    }

    /// Discards the waiting input, zeroing its box if one waited.
    pub(super) fn discard(&mut self) {
        self.mail.discard();
    }

    /// Asks the matte thread to drop its segmenter and zero its
    /// probabilities and working mattes.
    pub(super) fn drop_all(&mut self) {
        self.mail.drop_all = true;
        self.notify = true;
    }

    /// Asks the matte thread to zero its probabilities and working mattes
    /// and keep its segmenter (a new capture generation).
    pub(super) fn forget(&mut self) {
        self.mail.forget = true;
        self.notify = true;
    }

    /// The switch-off edge: discards the waiting input, clears the report
    /// (which also releases the unread-failure gate), asks for `drop_all`
    /// and moves the switch count, so a step taken before it reports
    /// nothing.
    pub(super) fn switch_off(&mut self) {
        self.mail.discard();
        self.mail.report = Report::default();
        self.mail.drop_all = true;
        self.mail.switches = self.mail.switches.wrapping_add(1);
        self.notify = true;
    }

    /// Swaps `own` in as the waiting input of `stamp`, filled for `kind`,
    /// replacing one that waits; `own` gets the old waiting box back (all
    /// zero unless it held an input the matte thread never took). False,
    /// and nothing moved, after [`Mailbox::stop`].
    pub(super) fn post(
        &mut self,
        own: &mut Box<[f32]>,
        stamp: FrameStamp,
        kind: SegmenterKind,
    ) -> bool {
        if self.mail.stop {
            return false;
        }
        std::mem::swap(&mut self.mail.waiting_box, own);
        self.mail.waiting = Some(Posted { stamp, kind });
        self.notify = true;
        true
    }
}

impl Mailbox {
    /// An empty mailbox with its waiting box (`SEGMENT_MAX_INPUT_LEN`
    /// zeros). Locks and notifies once, so Apple systems box the primitives
    /// here and not per frame.
    pub(super) fn new() -> Mailbox {
        let mailbox = Mailbox {
            mail: Mutex::new(Mail {
                waiting: None,
                waiting_box: vec![0.0; SEGMENT_MAX_INPUT_LEN].into_boxed_slice(),
                in_flight: None,
                report: Report::default(),
                stop: false,
                drop_all: false,
                forget: false,
                switches: 0,
                ended: false,
            }),
            changed: Condvar::new(),
            sections: AtomicU64::new(0),
        };
        drop(super::lock(&mailbox.mail));
        mailbox.changed.notify_all();
        mailbox
    }

    /// Runs `body` under the lock: the inference thread's one critical
    /// section per frame with the effect on, and the switch-off edge's.
    /// A poisoned lock is entered through its inner value and reported by
    /// [`Desk::poisoned`]. Notifies the matte thread after the lock when
    /// `body` posted or set a control.
    pub(super) fn section<R>(&self, body: impl FnOnce(&mut Desk<'_>) -> R) -> R {
        self.sections.fetch_add(1, Ordering::Relaxed);
        let (mail, poisoned) = match self.mail.lock() {
            Ok(mail) => (mail, false),
            Err(poisoned) => (poisoned.into_inner(), true),
        };
        let mut desk = Desk {
            mail,
            poisoned,
            notify: false,
        };
        let result = body(&mut desk);
        let notify = desk.notify;
        drop(desk);
        if notify {
            self.changed.notify_all();
        }
        result
    }

    /// Waits (no timeout; every post and control notifies, and the
    /// predicate is read under the lock) until `stop`, or `drop_all`, or
    /// `forget`, or a waiting input with no unread failure. Then, in that
    /// order: `Stop`; `DropAll` (consumed, and a pending `forget` with it);
    /// `Forget` (consumed); or takes the input: swaps `own` (zero) with the
    /// waiting box, sets it in flight under the current switch count with
    /// its kind and `build: !holds` (`holds`: the matte thread holds a
    /// segmenter), and reads `store.count()` in the same section. A
    /// poisoned lock gives `Stop`.
    pub(super) fn next(&self, own: &mut Box<[f32]>, store: &MatteStore, holds: bool) -> Next {
        let Ok(mut mail) = self.mail.lock() else {
            return Next::Stop;
        };
        loop {
            if let Some(next) = decide(&mut mail, own, store, holds) {
                return next;
            }
            mail = match self.changed.wait(mail) {
                Ok(mail) => mail,
                Err(_) => return Next::Stop,
            };
        }
    }

    /// The same decision as [`Mailbox::next`] without the wait: `None`
    /// where `next` would wait.
    #[cfg(test)]
    pub(super) fn try_next(
        &self,
        own: &mut Box<[f32]>,
        store: &MatteStore,
        holds: bool,
    ) -> Option<Next> {
        let Ok(mut mail) = self.mail.lock() else {
            return Some(Next::Stop);
        };
        decide(&mut mail, own, store, holds)
    }

    /// After a step: clears the step in flight and, when no switch-off edge
    /// came since it was taken, writes `outcome` into the report (`built`,
    /// one more success, or the failure with the step's stamp and kind). On a
    /// failure, written or not, also discards the waiting input. Writes
    /// through the inner value of a poisoned lock.
    pub(super) fn finish(&self, outcome: Outcome) {
        let mut mail = super::lock(&self.mail);
        let taken = mail.in_flight.take();
        let current = taken.filter(|step| step.switches == mail.switches);
        let report = &mut mail.report;
        match (outcome, current) {
            (Outcome::Built, Some(step)) => report.built = Some(step.stamp),
            (Outcome::Ran, Some(step)) => {
                let ran = &mut report.successes[kind_index(step.kind)];
                *ran = ran.saturating_add(1);
            }
            (Outcome::NotReady, Some(_)) => report.not_ready = true,
            (Outcome::Failed(kind), Some(step)) => {
                report.failure = Some(Failure {
                    kind,
                    stamp: step.stamp,
                    segmenter: step.kind,
                });
            }
            (_, None) => {}
        }
        if matches!(outcome, Outcome::Failed(_)) {
            mail.discard();
        }
        drop(mail);
        // Wakes nobody in the loop (the matte thread is the one waiter, and
        // it is the caller); lets a test wait for a step's end.
        self.changed.notify_all();
    }

    /// Stops the matte thread: no input is posted after it, the waiting one
    /// is discarded, and the thread's wait returns `Stop`.
    pub(super) fn stop(&self) {
        let mut mail = super::lock(&self.mail);
        mail.stop = true;
        mail.discard();
        drop(mail);
        self.changed.notify_all();
    }

    /// The matte thread's guard: it has ended (through the inner value of a
    /// poisoned lock).
    pub(super) fn end(&self) {
        super::lock(&self.mail).ended = true;
    }

    /// How many sections ran.
    #[cfg(test)]
    pub(super) fn sections(&self) -> u64 {
        self.sections.load(Ordering::Relaxed)
    }

    /// Whether no input waits and the waiting box is all zero.
    #[cfg(test)]
    pub(super) fn waiting_is_empty_and_zero(&self) -> bool {
        let mail = super::lock(&self.mail);
        mail.waiting.is_none() && mail.waiting_box.iter().all(|&v| v == 0.0)
    }

    /// Poisons the lock, as a thread that panicked while holding it would.
    #[cfg(test)]
    pub(super) fn poison(&self) {
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _held = self.mail.lock();
            panic!("poisoning the mailbox");
        }));
        assert!(poisoned.is_err());
    }
}

/// The one decision of [`Mailbox::next`] and `try_next`, under the lock.
fn decide(mail: &mut Mail, own: &mut Box<[f32]>, store: &MatteStore, holds: bool) -> Option<Next> {
    if mail.stop {
        return Some(Next::Stop);
    }
    if mail.drop_all {
        mail.drop_all = false;
        mail.forget = false;
        return Some(Next::DropAll);
    }
    if mail.forget {
        mail.forget = false;
        return Some(Next::Forget);
    }
    if mail.report.failure.is_some() {
        return None;
    }
    let Posted { stamp, kind } = mail.waiting.take()?;
    std::mem::swap(&mut mail.waiting_box, own);
    // Only a landscape input is ever a build: a multiclass segmenter comes
    // from the loop's slot, prepared on its own thread.
    mail.in_flight = Some(InFlight {
        stamp,
        switches: mail.switches,
        kind,
        build: !holds && kind == SegmenterKind::Landscape,
    });
    Some(Next::Input {
        stamp,
        kind,
        store_count: store.count(),
    })
}

/// Prints nothing of the mail: no buffer and no stamp.
impl fmt::Debug for Mailbox {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mailbox").finish_non_exhaustive()
    }
}

/// Prints no buffer and no stamp.
impl fmt::Debug for Mail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mail")
            .field("waiting", &self.waiting.is_some())
            .field("stop", &self.stop)
            .field("drop_all", &self.drop_all)
            .field("forget", &self.forget)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
}

/// The last four mattes of each size the matte thread made, for the output
/// thread to find the one for its frame (ADR-0028, item 3).
pub(super) struct MatteStore {
    /// Four mattes of each kind's size, in [`KINDS`]' order, made in
    /// [`MatteStore::new`].
    slots: Mutex<[[Matte; 4]; 2]>,
    /// Moved by every [`MatteStore::clear`], under the slots' lock: a matte
    /// run on an input taken before a clear is refused.
    count: AtomicU64,
    /// How many times the slots' lock was asked for, for the tests that the
    /// effect off takes no lock. Kept in every build (one relaxed add a
    /// lock): the crate's log-line scan measures only whole items marked
    /// for tests.
    locks: AtomicU64,
}

impl MatteStore {
    /// Four empty mattes of each size. Locks once, so Apple systems box the
    /// primitive here. `None` only when a matte cannot be made.
    pub(super) fn new() -> Option<MatteStore> {
        let [a, b, c, d] = [mattes()?, mattes()?, mattes()?, mattes()?];
        let [[a0, a1], [b0, b1], [c0, c1], [d0, d1]] = [a, b, c, d];
        let store = MatteStore {
            slots: Mutex::new([[a0, b0, c0, d0], [a1, b1, c1, d1]]),
            count: AtomicU64::new(0),
            locks: AtomicU64::new(0),
        };
        drop(super::lock(&store.slots));
        Some(store)
    }

    /// Asks for the slots' lock, counting the request.
    fn slots(&self) -> LockResult<MutexGuard<'_, [[Matte; 4]; 2]>> {
        self.locks.fetch_add(1, Ordering::Relaxed);
        self.slots.lock()
    }

    /// How many times the slots' lock was asked for since construction.
    #[cfg(test)]
    pub(super) fn locks(&self) -> u64 {
        self.locks.load(Ordering::Relaxed)
    }

    /// The count, to be handed back to [`MatteStore::put`].
    pub(super) fn count(&self) -> u64 {
        self.count.load(Ordering::Acquire)
    }

    /// Stores a copy of `matte` among the slots of its size. False, and
    /// nothing stored, when the lock is poisoned, `count` is not the
    /// store's (the input was taken before a clear), `matte` is unstamped
    /// or of a size of neither kind. It compares `count` under the slots'
    /// lock, the one `clear` takes, so no clear falls between the check and
    /// the copy. Overwrites an unstamped slot or one of another generation
    /// first, otherwise the one of the lowest sequence.
    pub(super) fn put(&self, matte: &Matte, count: u64) -> bool {
        let (Some(stamp), Some(size)) = (matte.stamp(), size_index(matte)) else {
            return false;
        };
        let Ok(mut all) = self.slots() else {
            return false;
        };
        let Some(slots) = all.get_mut(size) else {
            return false;
        };
        if self.count.load(Ordering::Acquire) != count {
            return false;
        }
        // Unstamped (`None`) first, then another generation (`(false, _)`),
        // then this generation's lowest sequence.
        let evict_order = |slot: &&mut Matte| {
            slot.stamp().map(|kept| {
                let same = kept.generation() == stamp.generation();
                (same, if same { kept.sequence() } else { 0 })
            })
        };
        slots
            .iter_mut()
            .min_by_key(evict_order)
            .is_some_and(|slot| slot.copy_from(matte))
    }

    /// `Some(i)`: `out[i]`, of the same size, holds the newest kept matte of
    /// either size usable for `frame` (`Matte::usable_for`: same
    /// generation, within that function's rule of age, never a later
    /// frame's). `None` when none is, or the lock is poisoned. Every `out`
    /// other than the one written is cleared, and only if stamped (an
    /// unstamped copy is all zero by construction, so clearing it is a
    /// check, not a write).
    pub(super) fn copy_for(&self, frame: FrameStamp, out: &mut [Matte; 2]) -> Option<usize> {
        let found = self.slots().ok().and_then(|all| {
            let kept = all
                .iter()
                .enumerate()
                .flat_map(|(size, slots)| slots.iter().map(move |slot| (size, slot)));
            let (size, slot) = kept
                .filter(|(_, slot)| slot.usable_for(frame))
                .max_by_key(|(_, slot)| slot.stamp().map(FrameStamp::sequence))?;
            out.get_mut(size)?.copy_from(slot).then_some(size)
        });
        for (size, matte) in out.iter_mut().enumerate() {
            if found != Some(size) && matte.stamp().is_some() {
                matte.clear();
            }
        }
        found
    }

    /// Clears every slot of both sizes and moves the count; a poisoned lock
    /// is cleared through its inner value. Never fails.
    pub(super) fn clear(&self) {
        let mut slots = self.slots().unwrap_or_else(PoisonError::into_inner);
        self.count.fetch_add(1, Ordering::AcqRel);
        slots.iter_mut().flatten().for_each(Matte::clear);
    }
}

/// Prints no matte and no stamp.
impl fmt::Debug for MatteStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatteStore").finish_non_exhaustive()
    }
}

/// The smoothstep's bounds (ADR-0028, item 7): at or below the lower a
/// texel of the shaped and blurred probability is background, at or above
/// the upper the person. The pair was chosen with the erosion from panels
/// shown to the maintainer, and then measured over twenty replays on both
/// model kinds (ADR-0028, the amendment on the matte's chain).
const SMOOTHSTEP_LOW: f32 = 0.30;
const SMOOTHSTEP_HIGH: f32 = 0.55;

/// The smoothstep's bounds for `kind`'s weights: one pair for both kinds,
/// by that measurement.
pub(super) fn smoothstep_bounds(kind: SegmenterKind) -> (f32, f32) {
    match kind {
        SegmenterKind::Landscape | SegmenterKind::Multiclass => (SMOOTHSTEP_LOW, SMOOTHSTEP_HIGH),
    }
}

/// All the matte thread may reach: the mailbox, the store and the loop's
/// halt flags (booleans only). Never the loop's shared state, the pair
/// slot or a pair, so a matte thread left inside a hung run keeps no
/// camera frame, plan or status of the stopped loop alive.
pub(super) struct MatteLink {
    pub(super) mailbox: Mailbox,
    pub(super) store: MatteStore,
    pub(super) halt: Arc<Mutex<Halt>>,
    pub(super) halt_changed: Arc<Condvar>,
    /// How long the matte thread's runs took, for the "loop stopped" line.
    pub(super) runs: RunTimes,
}

impl MatteLink {
    /// The mailbox, the store and no run times yet, beside the loop's halt
    /// flags. `None` only when a matte of the model's size cannot be made.
    pub(super) fn new(halt: Arc<Mutex<Halt>>, halt_changed: Arc<Condvar>) -> Option<MatteLink> {
        Some(MatteLink {
            mailbox: Mailbox::new(),
            store: MatteStore::new()?,
            halt,
            halt_changed,
            runs: RunTimes::default(),
        })
    }
}

/// The upper ends (exclusive) of [`RunTimes`]' cells but the last.
const RUN_BOUNDS: [Duration; 5] = [
    Duration::from_millis(20),
    Duration::from_millis(33),
    Duration::from_millis(50),
    Duration::from_millis(66),
    Duration::from_millis(90),
];

/// How long the matte thread's runs took, by the segmenter's kind (in
/// [`KINDS`]' order) and by time: under 20, 33, 50, 66 and 90 ms, and 90 ms
/// or more. Every run that returned is noted once, a failed one included;
/// a run that panicked, a build, a step that was not ready and a run whose
/// clock read earlier after it than before it are not. Made with the
/// loop's [`MatteLink`] and read once, when the loop's output thread ends:
/// a run that returns after that is not in the loop's record. Relaxed
/// counters: counts, not an order between threads.
#[derive(Default)]
pub(super) struct RunTimes {
    counts: [[AtomicU64; 6]; 2],
}

impl RunTimes {
    /// Counts one run of `kind` that took `run`.
    pub(super) fn note(&self, kind: SegmenterKind, run: Duration) {
        let cell = RUN_BOUNDS
            .iter()
            .position(|&bound| run < bound)
            .unwrap_or(RUN_BOUNDS.len());
        let row = self.counts.get(kind_index(kind));
        if let Some(count) = row.and_then(|row| row.get(cell)) {
            count.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// The counts so far, by kind, then by cell.
    pub(super) fn snapshot(&self) -> [[u64; 6]; 2] {
        self.counts
            .each_ref()
            .map(|kind| kind.each_ref().map(|count| count.load(Ordering::Relaxed)))
    }
}

/// Prints nothing of the mailbox or the store.
impl fmt::Debug for MatteLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatteLink").finish_non_exhaustive()
    }
}

/// The matte thread's own buffers, all made before the loop's threads
/// start.
pub(super) struct MatteBuffers {
    /// `SEGMENT_MAX_INPUT_LEN` values; all zero whenever the thread waits.
    own: Box<[f32]>,
    /// `SEGMENT_MAX_LEN` values; the last run's probabilities in its
    /// kind's leading part, shaped and blurred in place after the run
    /// ([`close_then_erode`], then [`blur_probabilities`]).
    probabilities: Box<[f32]>,
    /// The mattes written from the probabilities, one of each kind's size,
    /// then stored.
    work: [Matte; 2],
}

impl MatteBuffers {
    /// Zeroed buffers of the largest kind's sizes and a working matte of
    /// each. `None` only when a matte cannot be made.
    pub(super) fn new() -> Option<MatteBuffers> {
        Some(MatteBuffers {
            own: vec![0.0; SEGMENT_MAX_INPUT_LEN].into_boxed_slice(),
            probabilities: vec![0.0; SEGMENT_MAX_LEN].into_boxed_slice(),
            work: mattes()?,
        })
    }

    /// Zeroes the whole of the probabilities and both working mattes.
    fn forget(&mut self) {
        self.probabilities.fill(0.0);
        self.work.iter_mut().for_each(Matte::clear);
    }
}

/// Prints no buffer.
impl fmt::Debug for MatteBuffers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatteBuffers").finish_non_exhaustive()
    }
}

/// Marks the matte thread ended when it drops, however the thread ends (a
/// panic included): first the loop's slot is closed, so no prepared
/// segmenter can be put after its last emptying; then the mailbox says so
/// (the inference thread then closes the stage) and the stop's wait is
/// woken.
struct MatteDone<'a, S>(&'a MatteLink, Option<&'a PreparedSlot<S>>);

impl<S> Drop for MatteDone<'_, S> {
    fn drop(&mut self) {
        if let Some(slot) = self.1 {
            slot.close();
        }
        self.0.mailbox.end();
        super::lock(&self.0.halt).matte_done = true;
        self.0.halt_changed.notify_all();
    }
}

/// Starts the matte thread, `garim-matte`, on `link` alone. It builds its
/// landscape segmenter with `make` only when it is handed a landscape input
/// while it holds none, takes a multiclass one from `slot` at a multiclass
/// input, and runs until the mailbox says stop. `clock` is the loop's
/// capture clock, read around each run for the link's [`RunTimes`].
///
/// # Errors
///
/// The loop's start error when the thread cannot be spawned.
pub(super) fn spawn_matte<S: Segment + Send + 'static>(
    link: Arc<MatteLink>,
    make: impl FnMut() -> Result<S, StageError> + Send + 'static,
    buffers: MatteBuffers,
    slot: Option<Arc<PreparedSlot<S>>>,
    clock: Clock,
) -> Result<JoinHandle<()>, StageError> {
    super::spawn("garim-matte", move || {
        let slot = slot.as_deref();
        let _done = MatteDone(&link, slot);
        // The inference thread's class: the matte is made beside detection,
        // for the output thread to compose the same frame with.
        let raised = platform::raise_loop_thread(LoopThread::Inference);
        tracing::debug!(?raised, "matte thread raised");
        drop(run(&link, make, buffers, slot, &clock));
    })
}

/// The matte thread's loop: takes what [`Mailbox::next`] hands it until
/// `Stop`, and returns its buffers then (the thread drops them).
fn run<S: Segment>(
    link: &MatteLink,
    mut make: impl FnMut() -> Result<S, StageError>,
    mut buffers: MatteBuffers,
    slot: Option<&PreparedSlot<S>>,
    clock: &Clock,
) -> MatteBuffers {
    let mut segmenter: Option<S> = None;
    loop {
        match link
            .mailbox
            .next(&mut buffers.own, &link.store, segmenter.is_some())
        {
            Next::Stop => return buffers,
            Next::DropAll => {
                // The slot is decided before the held segmenter is dropped.
                // It is emptied unless the effect is wanted and the
                // multiclass model is still allowed: a step taken late (the
                // off and the next on both land before it) then finds the
                // one model the new period will take and keeps it. With the
                // effect off it is emptied, so under 그대로 no model stays
                // loaded once this step is taken. A stage closed by rule
                // while the effect is on keeps what waits until the next
                // switch-off or the loop's end.
                if let Some(slot) = slot {
                    slot.empty_unless_wanted();
                }
                dropped(segmenter.take());
                buffers.forget();
            }
            // A new capture generation: the segmenter is the same model.
            Next::Forget => {
                buffers.forget();
            }
            Next::Input {
                stamp,
                kind,
                store_count,
            } => {
                let mut taken = Taken {
                    segmenter: &mut segmenter,
                    buffers: &mut buffers,
                    slot,
                    clock,
                    runs: &link.runs,
                };
                let outcome = taken.step(&link.store, &mut make, (stamp, kind), store_count);
                buffers.own.fill(0.0);
                if let Outcome::Failed(kind) = outcome {
                    buffers.forget();
                    if kind != FailureKind::Retry {
                        dropped(segmenter.take());
                    }
                }
                link.mailbox.finish(outcome);
            }
        }
    }
}

/// What one step of the matte thread works on.
struct Taken<'a, S> {
    segmenter: &'a mut Option<S>,
    buffers: &'a mut MatteBuffers,
    /// The loop's slot, where a prepared multiclass segmenter waits.
    slot: Option<&'a PreparedSlot<S>>,
    /// The loop's capture clock, read before and after each run.
    clock: &'a Clock,
    /// Where each run's time is noted.
    runs: &'a RunTimes,
}

impl<S: Segment> Taken<'_, S> {
    /// Builds the landscape segmenter (the input is not run) or runs what
    /// is held on the own box, makes and stores the matte, after
    /// [`Taken::hold_for`] made what is held the input's kind: a take is
    /// followed by the run in the same step. The build and the run are
    /// under one catch: a panic in the build is `Build`, one in the run, in
    /// making the matte or in the store's `put` is `Panic`.
    fn step(
        &mut self,
        store: &MatteStore,
        make: &mut impl FnMut() -> Result<S, StageError>,
        (stamp, kind): (FrameStamp, SegmenterKind),
        store_count: u64,
    ) -> Outcome {
        if !self.hold_for(kind) {
            return Outcome::NotReady;
        }
        debug_assert!(
            self.segmenter
                .as_ref()
                .is_none_or(|held| held.kind() == kind)
        );
        // After the drop: a panic in the build that follows is `Build`.
        let building = self.segmenter.is_none();
        debug_assert!(!building || kind == SegmenterKind::Landscape);
        let caught = super::catch(|| match self.segmenter.as_mut() {
            None => match make() {
                Ok(segmenter) => {
                    *self.segmenter = Some(segmenter);
                    Outcome::Built
                }
                Err(_) => Outcome::Failed(FailureKind::Build),
            },
            Some(segmenter) => {
                let buffers = &mut *self.buffers;
                let before = (self.clock)();
                let ran = segmenter.segment(&buffers.own, &mut buffers.probabilities);
                // A run that returned, failed or not; a clock that went back
                // gives no time, and nothing is noted.
                if let Some(took) = (self.clock)().checked_duration_since(before) {
                    self.runs.note(segmenter.kind(), took);
                }
                match ran {
                    Ok(()) => {
                        matte_and_store(buffers, store, stamp, segmenter.kind(), store_count);
                        Outcome::Ran
                    }
                    Err(error) => Outcome::Failed(failure_of(error.recovery)),
                }
            }
        });
        caught.unwrap_or(Outcome::Failed(if building {
            FailureKind::Build
        } else {
            FailureKind::Panic
        }))
    }

    /// Makes what is held the input's kind, before a step. At a multiclass
    /// input while not holding a multiclass segmenter: the ready one is
    /// taken from the slot, what was held dropped after it and the leftover
    /// probabilities and working mattes zeroed; a prepared segmenter of
    /// another kind is dropped. False ("not ready") when none of that kind
    /// waits: nothing held is touched. At a landscape input while holding a
    /// multiclass segmenter: that one is dropped and the leftover
    /// probabilities and working mattes zeroed.
    fn hold_for(&mut self, kind: SegmenterKind) -> bool {
        let held_kind = self.segmenter.as_ref().map(Segment::kind);
        if kind == SegmenterKind::Multiclass && held_kind != Some(kind) {
            let Some((ready, waited)) = self.slot.and_then(PreparedSlot::take_timed) else {
                return false;
            };
            if ready.kind() != kind {
                dropped(Some(ready));
                return false;
            }
            dropped(self.segmenter.replace(ready));
            self.buffers.forget();
            // From the start of the worker's turn that prepared it, not from
            // the ask (the inference thread's, with no time stored).
            let after_ms = u64::try_from(waited.as_millis()).unwrap_or(u64::MAX);
            tracing::info!(
                after_ms,
                kind = "multiclass",
                "the background effect switched model"
            );
        } else if kind == SegmenterKind::Landscape && held_kind == Some(SegmenterKind::Multiclass) {
            dropped(self.segmenter.take());
            self.buffers.forget();
        }
        true
    }
}

/// Makes the matte of `stamp`'s frame from this run's probabilities and
/// stores it: the probabilities are closed and eroded in place
/// ([`close_then_erode`]: the outline one texel inside the person, so the
/// camera's mixed pixels along it are not kept), then blurred in place
/// ([`blur_probabilities`]), then the smoothstep of each is the matte
/// ([`matte_alpha`]). Each matte is made from the run on the one frame it
/// was run on; no other frame's run or matte weighs in it (ADR-0028, item
/// 7; every pass reaches only within this run's plane). A `put` the store
/// refuses is still a run that answered.
fn matte_and_store(
    buffers: &mut MatteBuffers,
    store: &MatteStore,
    stamp: FrameStamp,
    kind: SegmenterKind,
    store_count: u64,
) {
    after_run_seam();
    let length = kind.len();
    close_then_erode(
        &mut buffers.probabilities[..length],
        kind.width(),
        kind.height(),
    );
    blur_probabilities(
        &mut buffers.probabilities[..length],
        kind.width(),
        kind.height(),
    );
    let work = &mut buffers.work[kind_index(kind)];
    matte_alpha(
        &buffers.probabilities[..length],
        work.alpha_mut(),
        smoothstep_bounds(kind),
    );
    work.commit(stamp);
    store.put(work, store_count);
}

/// The test seam right after a run that answered: in tests it can panic, to
/// pin how far the step's catch reaches; otherwise it does nothing.
#[cfg(test)]
fn after_run_seam() {
    tests::panic_if_asked();
}

#[cfg(not(test))]
fn after_run_seam() {}

/// A run's error as the inference thread's rule reads it: a run that waits
/// for the user or a device is retried.
pub(super) fn failure_of(recovery: Recovery) -> FailureKind {
    match recovery {
        Recovery::Retry | Recovery::WaitForUser | Recovery::WaitForDevice => FailureKind::Retry,
        Recovery::Restart => FailureKind::Restart,
        Recovery::Fatal => FailureKind::Fatal,
    }
}

#[cfg(test)]
mod tests {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::time::Duration;

    use garim_core::test_support::fixed_generation;
    use garim_core::{CaptureTime, FrameBuffer, FrameSize, FrameStamp, Matte, PixelFormat};
    use garim_vision::{SEGMENT_HEIGHT, SEGMENT_WIDTH};
    use proptest::prelude::*;

    use super::super::SegmenterChoice;
    use super::super::switch::{Flags, PreparedSlot, Preparing};
    use super::*;

    /// The stamp of frame `sequence` of generation `generation`, captured
    /// `nanos` nanoseconds after the clock's origin.
    fn stamp_at(generation: u64, sequence: u64, nanos: u64) -> FrameStamp {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
        let time = CaptureTime::from_duration(Duration::from_nanos(nanos));
        buffer
            .frame(fixed_generation(generation), sequence, time)
            .stamp()
    }

    /// The stamp of frame `sequence` of generation `generation`, a
    /// thirtieth of a second per frame.
    fn stamp(generation: u64, sequence: u64) -> FrameStamp {
        stamp_at(generation, sequence, sequence.saturating_mul(33_333_333))
    }

    fn input_of(value: f32) -> Box<[f32]> {
        vec![value; SEGMENT_MAX_INPUT_LEN].into_boxed_slice()
    }

    fn all(values: &[f32], value: f32) -> bool {
        values.iter().all(|&v| v == value)
    }

    fn waiting_is_empty_and_zero(mailbox: &Mailbox) -> bool {
        let mail = super::super::lock(&mailbox.mail);
        mail.waiting.is_none() && all(&mail.waiting_box, 0.0)
    }

    fn post(mailbox: &Mailbox, own: &mut Box<[f32]>, at: FrameStamp) -> bool {
        post_kind(mailbox, own, at, SegmenterKind::Landscape)
    }

    fn post_kind(
        mailbox: &Mailbox,
        own: &mut Box<[f32]>,
        at: FrameStamp,
        kind: SegmenterKind,
    ) -> bool {
        mailbox.section(|desk| desk.post(own, at, kind))
    }

    /// Posts an input of `value` for `at` and takes it, as the matte thread
    /// would, so a step is in flight.
    fn take(mailbox: &Mailbox, store: &MatteStore, at: FrameStamp) {
        let mut own = input_of(0.5);
        assert!(post(mailbox, &mut own, at), "premise: posted");
        let mut matte_own = input_of(0.0);
        let next = mailbox.try_next(&mut matte_own, store, false);
        assert!(
            matches!(next, Some(Next::Input { stamp: taken, .. }) if taken ==at),
            "premise: taken"
        );
    }

    // --- The mailbox ---

    /// Newest wins: the second post replaces the first, and the first box
    /// comes back to the poster for its next frame.
    #[test]
    fn matte_mailbox_newest_replaces_waiting() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        let mut first = input_of(1.0);
        let first_box = first.as_ptr();
        assert!(post(&mailbox, &mut first, stamp(1, 1)));
        assert!(all(&first, 0.0), "the poster gets the zero box back");
        let mut second = input_of(2.0);
        let second_box = second.as_ptr();
        assert!(post(&mailbox, &mut second, stamp(1, 2)));
        assert_eq!(second.as_ptr(), first_box, "the first box came back");
        assert!(all(&second, 1.0));
        let mut own = input_of(0.0);
        let next = mailbox.try_next(&mut own, &store, false);
        assert_eq!(
            next,
            Some(Next::Input {
                stamp: stamp(1, 2),
                kind: SegmenterKind::Landscape,
                store_count: store.count()
            })
        );
        assert_eq!(own.as_ptr(), second_box);
        assert!(all(&own, 2.0));
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            None,
            "one input only"
        );
        assert_eq!(mailbox.sections(), 2);
    }

    /// The take swaps boxes: the matte thread's zero box becomes the
    /// waiting box and the posted box its own; nothing is copied.
    #[test]
    fn a_take_swaps_in_the_matte_threads_zero_box() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        mailbox.section(|desk| desk.switch_off());
        assert_eq!(mailbox.section(|desk| desk.switches()), 1);
        let mut posted = input_of(3.0);
        let posted_box = posted.as_ptr();
        assert!(post(&mailbox, &mut posted, stamp(1, 4)));
        let mut own = input_of(0.0);
        let own_box = own.as_ptr();
        // `next` returns at once: a control and an input wait.
        assert_eq!(mailbox.next(&mut own, &store, false), Next::DropAll);
        let next = mailbox.next(&mut own, &store, false);
        assert!(matches!(next, Next::Input { stamp: taken, .. } if taken == stamp(1, 4)));
        assert_eq!(own.as_ptr(), posted_box);
        assert!(all(&own, 3.0));
        let mail = super::super::lock(&mailbox.mail);
        assert_eq!(mail.waiting_box.as_ptr(), own_box);
        assert!(all(&mail.waiting_box, 0.0));
        assert_eq!(mail.waiting, None);
        assert_eq!(
            mail.in_flight,
            Some(InFlight {
                stamp: stamp(1, 4),
                switches: 1,
                kind: SegmenterKind::Landscape,
                build: true,
            })
        );
    }

    /// Every discard zeroes the waiting box in the section that discards
    /// it: a failure's `finish`, `Desk::discard`, the switch-off edge and
    /// `stop`.
    #[test]
    fn a_discarded_input_is_zeroed_in_the_section_that_discards_it() {
        let store = MatteStore::new().unwrap();
        type Discard = fn(&Mailbox);
        let discards: [(&str, Discard); 4] = [
            ("finish", |m| m.finish(Outcome::Failed(FailureKind::Retry))),
            ("discard", |m| m.section(|desk| desk.discard())),
            ("switch_off", |m| m.section(|desk| desk.switch_off())),
            ("stop", |m| m.stop()),
        ];
        for (name, discard) in discards {
            let mailbox = Mailbox::new();
            take(&mailbox, &store, stamp(1, 1));
            let mut own = input_of(7.0);
            assert!(post(&mailbox, &mut own, stamp(1, 2)), "{name}");
            assert!(!waiting_is_empty_and_zero(&mailbox), "premise: {name}");
            discard(&mailbox);
            assert!(waiting_is_empty_and_zero(&mailbox), "{name}");
        }
    }

    /// An unread failure holds back the next input until the inference
    /// thread has read it; a control is not held back.
    #[test]
    fn an_unread_failure_holds_back_the_next_input_but_not_a_control() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        let mut own = input_of(0.0);
        take(&mailbox, &store, stamp(1, 1));
        mailbox.finish(Outcome::Failed(FailureKind::Retry));
        let mut input = input_of(1.0);
        assert!(post(&mailbox, &mut input, stamp(1, 2)));
        assert_eq!(mailbox.try_next(&mut own, &store, false), None);
        mailbox.section(|desk| desk.drop_all());
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            Some(Next::DropAll)
        );
        assert_eq!(mailbox.try_next(&mut own, &store, false), None);
        let report = mailbox.section(|desk| desk.take_report());
        assert_eq!(
            report.failure,
            Some(Failure {
                kind: FailureKind::Retry,
                stamp: stamp(1, 1),
                segmenter: SegmenterKind::Landscape,
            })
        );
        let next = mailbox.try_next(&mut own, &store, false);
        assert!(matches!(next, Some(Next::Input { stamp: taken, .. }) if taken ==stamp(1, 2)));
        mailbox.finish(Outcome::Failed(FailureKind::Restart));
        assert!(post(&mailbox, &mut input, stamp(1, 3)));
        assert_eq!(mailbox.try_next(&mut own, &store, false), None);
        mailbox.stop();
        assert_eq!(mailbox.try_next(&mut own, &store, false), Some(Next::Stop));
    }

    /// The order at the wait: stop, drop_all (which consumes a pending
    /// forget), forget, an input. Only the input waits for an unread
    /// failure.
    #[test]
    fn the_controls_come_before_an_input_in_order() {
        let store = MatteStore::new().unwrap();
        let mut own = input_of(0.0);
        let mailbox = Mailbox::new();
        take(&mailbox, &store, stamp(1, 1));
        mailbox.finish(Outcome::Failed(FailureKind::Retry));
        let mut input = input_of(1.0);
        assert!(post(&mailbox, &mut input, stamp(1, 2)));
        mailbox.section(|desk| {
            desk.forget();
            desk.drop_all();
        });
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            Some(Next::DropAll)
        );
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            None,
            "the forget went with the drop, and the input waits"
        );
        mailbox.section(|desk| desk.forget());
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            Some(Next::Forget)
        );
        assert_eq!(mailbox.try_next(&mut own, &store, false), None);
        mailbox.section(|desk| {
            desk.take_report();
            desk.forget();
        });
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            Some(Next::Forget)
        );
        let next = mailbox.try_next(&mut own, &store, false);
        assert!(matches!(next, Some(Next::Input { stamp: taken, .. }) if taken ==stamp(1, 2)));
        mailbox.finish(Outcome::Ran);
        assert!(post(&mailbox, &mut input, stamp(1, 3)));
        mailbox.section(|desk| {
            desk.forget();
            desk.drop_all();
        });
        mailbox.stop();
        assert_eq!(mailbox.try_next(&mut own, &store, false), Some(Next::Stop));
        assert_eq!(mailbox.try_next(&mut own, &store, false), Some(Next::Stop));
    }

    /// A step taken before the switch-off edge reports nothing after it.
    #[test]
    fn a_result_written_after_the_edge_is_not_reported() {
        let store = MatteStore::new().unwrap();
        for outcome in [
            Outcome::Built,
            Outcome::Ran,
            Outcome::Failed(FailureKind::Fatal),
            Outcome::Failed(FailureKind::Build),
        ] {
            let mailbox = Mailbox::new();
            take(&mailbox, &store, stamp(1, 1));
            mailbox.section(|desk| desk.switch_off());
            mailbox.finish(outcome);
            let (report, in_flight) =
                mailbox.section(|desk| (desk.take_report(), desk.in_flight()));
            assert_eq!(report, Report::default(), "{outcome:?}");
            assert_eq!(in_flight, None, "{outcome:?}");
        }
    }

    /// The edge clears an unread report, and with it the failure's gate.
    #[test]
    fn a_switch_off_clears_the_report() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        take(&mailbox, &store, stamp(1, 1));
        mailbox.finish(Outcome::Built);
        take(&mailbox, &store, stamp(1, 2));
        mailbox.finish(Outcome::Ran);
        take(&mailbox, &store, stamp(1, 3));
        mailbox.finish(Outcome::Failed(FailureKind::Panic));
        mailbox.section(|desk| desk.switch_off());
        assert_eq!(
            mailbox.section(|desk| desk.take_report()),
            Report::default()
        );
        let mut own = input_of(0.0);
        let mut input = input_of(1.0);
        assert!(post(&mailbox, &mut input, stamp(1, 4)));
        assert_eq!(
            mailbox.try_next(&mut own, &store, false),
            Some(Next::DropAll)
        );
        let next = mailbox.try_next(&mut own, &store, false);
        assert!(matches!(next, Some(Next::Input { stamp: taken, .. }) if taken ==stamp(1, 4)));
    }

    #[test]
    fn nothing_is_posted_after_stop() {
        let mailbox = Mailbox::new();
        mailbox.stop();
        let mut own = input_of(4.0);
        let own_box = own.as_ptr();
        assert!(!post(&mailbox, &mut own, stamp(1, 1)));
        assert!(waiting_is_empty_and_zero(&mailbox));
        assert_eq!(own.as_ptr(), own_box);
        assert!(all(&own, 4.0));
    }

    /// A poisoned mailbox is entered and said to be poisoned on the
    /// inference side; the matte side stops; nothing panics.
    #[test]
    fn a_poisoned_mailbox_stops_the_matte_side_and_says_so() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        take(&mailbox, &store, stamp(1, 1));
        let poison = catch_unwind(AssertUnwindSafe(|| {
            let _held = mailbox.mail.lock();
            panic!("poisoning the mailbox");
        }));
        assert!(poison.is_err(), "premise: poisoned");
        assert!(mailbox.section(|desk| desk.poisoned()));
        let mut own = input_of(0.0);
        assert_eq!(mailbox.next(&mut own, &store, false), Next::Stop);
        mailbox.finish(Outcome::Ran);
        mailbox.end();
        assert!(mailbox.section(|desk| desk.ended() && desk.in_flight().is_none()));
    }

    // --- The store ---

    fn matte_of(generation: u64, sequence: u64, value: u8) -> Matte {
        let mut matte = Matte::new(SEGMENT_WIDTH, SEGMENT_HEIGHT).unwrap();
        matte.alpha_mut().fill(value);
        matte.commit(stamp(generation, sequence));
        matte
    }

    fn empty_matte() -> Matte {
        Matte::new(SEGMENT_WIDTH, SEGMENT_HEIGHT).unwrap()
    }

    /// What `copy_for(frame)` gives: the stamp's sequence and the first
    /// weight, or `None`.
    fn given_for(store: &MatteStore, frame: FrameStamp) -> Option<(u64, u8)> {
        let mut out = empty_pair();
        let found = store.copy_for(frame, &mut out);
        let stamped = out.iter().filter(|matte| matte.stamp().is_some()).count();
        assert_eq!(
            stamped,
            usize::from(found.is_some()),
            "only the one written is stamped"
        );
        let out = &out[found?];
        Some((out.stamp().map_or(0, FrameStamp::sequence), out.alpha()[0]))
    }

    #[test]
    fn a_poisoned_matte_store_gives_no_matte() {
        let store = MatteStore::new().unwrap();
        assert!(store.put(&matte_of(1, 5, 9), store.count()));
        let poison = catch_unwind(AssertUnwindSafe(|| {
            let _held = store.slots.lock();
            panic!("poisoning the store");
        }));
        assert!(poison.is_err(), "premise: poisoned");
        let mut out = [matte_of(1, 5, 9), empty_matte()];
        assert_eq!(store.copy_for(stamp(1, 5), &mut out), None);
        assert_eq!(out[0].stamp(), None);
        assert!(out[0].alpha().iter().all(|&a| a == 0));
        assert!(!store.put(&matte_of(1, 6, 9), store.count()));
        let count = store.count();
        store.clear();
        assert_ne!(store.count(), count, "a clear moves the count");
    }

    #[test]
    fn a_matte_run_before_a_clear_is_not_stored() {
        let store = MatteStore::new().unwrap();
        let before = store.count();
        store.clear();
        assert!(!store.put(&matte_of(1, 5, 9), before));
        assert_eq!(given_for(&store, stamp(1, 5)), None);
        assert!(!store.put(&empty_matte(), store.count()), "unstamped");
        assert_eq!(given_for(&store, stamp(1, 5)), None);
        assert!(store.put(&matte_of(1, 5, 9), store.count()));
        assert_eq!(given_for(&store, stamp(1, 5)), Some((5, 9)));
    }

    /// The newest matte usable for the frame, never a later frame's.
    #[test]
    fn the_store_gives_the_newest_matte_usable_for_the_frame() {
        let store = MatteStore::new().unwrap();
        for (sequence, value) in [(4, 40), (5, 50), (6, 60)] {
            assert!(store.put(&matte_of(1, sequence, value), store.count()));
        }
        assert_eq!(given_for(&store, stamp(1, 5)), Some((5, 50)));
        assert_eq!(given_for(&store, stamp(1, 4)), Some((4, 40)));
    }

    #[test]
    fn a_put_evicts_another_generation_first_then_the_oldest() {
        let store = MatteStore::new().unwrap();
        assert!(store.put(&matte_of(1, 9, 19), store.count()));
        for sequence in [1, 2, 3] {
            assert!(store.put(&matte_of(2, sequence, 20), store.count()));
        }
        assert_eq!(given_for(&store, stamp(1, 9)), Some((9, 19)), "premise");
        assert!(store.put(&matte_of(2, 4, 20), store.count()));
        assert_eq!(given_for(&store, stamp(1, 9)), None, "the other generation");
        assert_eq!(given_for(&store, stamp(2, 1)), Some((1, 20)));
        assert!(store.put(&matte_of(2, 5, 20), store.count()));
        assert_eq!(given_for(&store, stamp(2, 1)), None, "the oldest");
        for sequence in [2, 3, 4, 5] {
            assert_eq!(
                given_for(&store, stamp(2, sequence)),
                Some((sequence, 20)),
                "{sequence}"
            );
        }
    }

    /// A matte of `kind`'s size for frame `sequence`, every weight `value`.
    fn matte_of_kind(kind: SegmenterKind, sequence: u64, value: u8) -> Matte {
        let mut matte = Matte::new(kind.width(), kind.height()).unwrap();
        matte.alpha_mut().fill(value);
        matte.commit(stamp(1, sequence));
        matte
    }

    /// Two empty mattes, one of each size, as the output thread holds them.
    fn empty_pair() -> [Matte; 2] {
        mattes().unwrap()
    }

    /// What `copy_for(frame)` gives into a pair: the index, the stamp's
    /// sequence and the first weight of the matte found, and whether the
    /// other matte of the pair is unstamped and all zero.
    fn pair_for(
        store: &MatteStore,
        frame: FrameStamp,
        out: &mut [Matte; 2],
    ) -> Option<(usize, u64, u8)> {
        let found = store.copy_for(frame, out)?;
        let other = &out[1 - found];
        assert!(other.stamp().is_none() && other.alpha().iter().all(|&a| a == 0));
        let matte = &out[found];
        Some((
            found,
            matte.stamp().map_or(0, FrameStamp::sequence),
            matte.alpha()[0],
        ))
    }

    /// Each size keeps its own four slots: four square mattes do not push
    /// a landscape one out; the newest usable over both sizes is given, in
    /// the slot of its own size, and the other slot of `out` is cleared.
    #[test]
    fn the_store_keeps_each_size_apart_and_gives_the_newest_usable() {
        let store = MatteStore::new().unwrap();
        let (landscape, multiclass) = (SegmenterKind::Landscape, SegmenterKind::Multiclass);
        assert!(store.put(&matte_of_kind(landscape, 4, 40), store.count()));
        for sequence in [1, 2, 3, 5] {
            assert!(store.put(&matte_of_kind(multiclass, sequence, 50), store.count()));
        }
        let mut out = empty_pair();
        assert_eq!(pair_for(&store, stamp(1, 4), &mut out), Some((0, 4, 40)));
        assert_eq!(pair_for(&store, stamp(1, 5), &mut out), Some((1, 5, 50)));
        assert_eq!(pair_for(&store, stamp(1, 4), &mut out), Some((0, 4, 40)));
        let mut odd = Matte::new(64, 64).unwrap();
        odd.commit(stamp(1, 6));
        assert!(!store.put(&odd, store.count()), "a third size is refused");
    }

    /// With nothing usable both destinations are cleared.
    #[test]
    fn copy_for_clears_both_when_it_finds_none() {
        let store = MatteStore::new().unwrap();
        let mut out = [
            matte_of_kind(SegmenterKind::Landscape, 5, 9),
            matte_of_kind(SegmenterKind::Multiclass, 5, 9),
        ];
        assert_eq!(store.copy_for(stamp(1, 5), &mut out), None);
        for matte in &out {
            assert_eq!(matte.stamp(), None);
            assert!(matte.alpha().iter().all(|&a| a == 0));
        }
    }

    /// A clear empties the slots of both sizes.
    #[test]
    fn a_clear_empties_both_sizes() {
        let store = MatteStore::new().unwrap();
        assert!(store.put(
            &matte_of_kind(SegmenterKind::Landscape, 5, 9),
            store.count()
        ));
        assert!(store.put(
            &matte_of_kind(SegmenterKind::Multiclass, 5, 9),
            store.count()
        ));
        store.clear();
        assert_eq!(store.copy_for(stamp(1, 5), &mut empty_pair()), None);
    }

    /// The forget zeroes the whole of both long buffers and clears both
    /// working mattes.
    #[test]
    fn forget_zeroes_both_sizes() {
        let mut buffers = MatteBuffers::new().unwrap();
        assert_eq!(buffers.probabilities.len(), SEGMENT_MAX_LEN);
        assert_eq!(buffers.own.len(), SEGMENT_MAX_INPUT_LEN);
        buffers.probabilities.fill(0.5);
        buffers.work = [
            matte_of_kind(SegmenterKind::Landscape, 1, 7),
            matte_of_kind(SegmenterKind::Multiclass, 1, 7),
        ];
        buffers.forget();
        assert!(all(&buffers.probabilities, 0.0));
        for matte in &buffers.work {
            assert_eq!(matte.stamp(), None);
            assert!(matte.alpha().iter().all(|&a| a == 0));
        }
    }

    /// Both kinds use the one pair measured for them (ADR-0028).
    #[test]
    fn both_kinds_use_the_measured_smoothstep_bounds() {
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            assert_eq!(smoothstep_bounds(kind), (0.30, 0.55), "{kind:?}");
        }
    }

    /// The stamp of frame `sequence` of generation 1 captured at `millis`.
    fn stamp_ms(sequence: u64, millis: u64) -> FrameStamp {
        stamp_at(1, sequence, millis * 1_000_000)
    }

    /// A stored matte of frame 5 at 1000 ms: the frame before at any time;
    /// an older one under 200 ms and six frames; not at 200 ms, nor seven
    /// frames back however near in time.
    #[test]
    fn a_matte_past_the_rule_is_absent() {
        let store = MatteStore::new().unwrap();
        let mut matte = matte_of(1, 5, 9);
        matte.commit(stamp_ms(5, 1000));
        assert!(store.put(&matte, store.count()));
        assert_eq!(given_for(&store, stamp_ms(6, 1600)), Some((5, 9)));
        assert_eq!(given_for(&store, stamp_ms(7, 1066)), Some((5, 9)));
        assert_eq!(given_for(&store, stamp_ms(7, 1200)), None);
        assert_eq!(given_for(&store, stamp_ms(12, 1007)), None);
    }

    /// Of mattes 4 and 5 (1000 and 1033 ms), the newest the rule allows:
    /// 5 for frame 7 and for frame 10 at 165 ms after it; none for frame
    /// 11 at 200 ms after 5 (and seven frames after 4).
    #[test]
    fn the_store_gives_the_newest_matte_the_rule_allows() {
        let store = MatteStore::new().unwrap();
        for (sequence, millis, value) in [(4, 1000, 44), (5, 1033, 45)] {
            let mut matte = matte_of(1, sequence, value);
            matte.commit(stamp_ms(sequence, millis));
            assert!(store.put(&matte, store.count()));
        }
        assert_eq!(given_for(&store, stamp_ms(7, 1099)), Some((5, 45)));
        assert_eq!(given_for(&store, stamp_ms(10, 1198)), Some((5, 45)));
        assert_eq!(given_for(&store, stamp_ms(11, 1233)), None);
    }

    #[test]
    fn the_smoothstep_is_exact_at_its_bounds() {
        let probabilities = [
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            0.30,
            0.55,
            0.75,
            1.0,
            f32::INFINITY,
            f32::NAN,
            0.40,
            0.45,
        ];
        let mut alpha = [9_u8; 11];
        matte_alpha(
            &probabilities,
            &mut alpha,
            smoothstep_bounds(SegmenterKind::Landscape),
        );
        assert_eq!(alpha[..9], [0, 0, 0, 0, 255, 255, 255, 255, 0]);
        // Off the rounding edge, by the formula itself and by hand:
        // 0.40: t = 0.4, 0.16 * 2.2 = 0.352, * 255 = 89.76, so 90;
        // 0.45: t = 0.6, 0.36 * 1.8 = 0.648, * 255 = 165.24, so 165.
        let exact = |x: f32| {
            let t = (x - 0.30) / 0.25;
            (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8
        };
        assert_eq!(alpha[9..], [exact(0.40), exact(0.45)]);
        assert_eq!(alpha[9..], [90, 165]);
    }

    // --- The blur of the probabilities ---

    /// The landscape kind's plane size, 256 x 144.
    const W: usize = SEGMENT_WIDTH;
    const H: usize = SEGMENT_HEIGHT;

    /// A `width` x `height` plane holding `value(x, y)`.
    fn plane(width: usize, height: usize, value: impl Fn(usize, usize) -> f32) -> Vec<f32> {
        (0..width * height)
            .map(|i| value(i % width, i / width))
            .collect()
    }

    /// The landscape matte of `probabilities` blurred in place.
    fn blurred_matte(probabilities: &mut [f32]) -> Vec<u8> {
        blur_probabilities(probabilities, W, H);
        let mut alpha = vec![0_u8; probabilities.len()];
        matte_alpha(
            probabilities,
            &mut alpha,
            smoothstep_bounds(SegmenterKind::Landscape),
        );
        alpha
    }

    /// A single 1.0 spreads as the kernel in sixteenths: inside the plane,
    /// at the top-left and bottom-right corners and on the top edge, where
    /// the edge values repeat past the plane.
    #[test]
    fn the_blur_of_a_single_one_is_the_kernel() {
        let check = |(at_x, at_y): (usize, usize), sixteenths: &[(usize, usize, f32)]| {
            let mut p = plane(W, H, |x, y| f32::from(u8::from((x, y) == (at_x, at_y))));
            blur_probabilities(&mut p, W, H);
            let mut expected = vec![0.0_f32; W * H];
            for &(x, y, n) in sixteenths {
                expected[y * W + x] = n / 16.0;
            }
            assert_eq!(p, expected, "a one at ({at_x}, {at_y})");
        };
        check(
            (100, 50),
            &[
                (99, 49, 1.0),
                (100, 49, 2.0),
                (101, 49, 1.0),
                (99, 50, 2.0),
                (100, 50, 4.0),
                (101, 50, 2.0),
                (99, 51, 1.0),
                (100, 51, 2.0),
                (101, 51, 1.0),
            ],
        );
        check(
            (0, 0),
            &[(0, 0, 9.0), (1, 0, 3.0), (0, 1, 3.0), (1, 1, 1.0)],
        );
        check(
            (255, 143),
            &[
                (255, 143, 9.0),
                (254, 143, 3.0),
                (255, 142, 3.0),
                (254, 142, 1.0),
            ],
        );
        check(
            (10, 0),
            &[
                (9, 0, 3.0),
                (10, 0, 6.0),
                (11, 0, 3.0),
                (9, 1, 1.0),
                (10, 1, 2.0),
                (11, 1, 1.0),
            ],
        );
    }

    /// A constant plane keeps every value bit for bit, at both sizes.
    #[test]
    fn a_constant_plane_is_unchanged_bit_for_bit() {
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            for value in [0.3_f32, 0.45] {
                let mut p = vec![value; kind.len()];
                blur_probabilities(&mut p, kind.width(), kind.height());
                assert!(
                    p.iter().all(|v| v.to_bits() == value.to_bits()),
                    "{kind:?}, {value}"
                );
            }
        }
    }

    /// A step 0.25, 0.25, 0.625, 0.625 across gives the bytes 0, 21, 251,
    /// 255 across every row; the same step down gives them down every
    /// column. The inputs are not 0 and 1 because under (0.30, 0.55) the
    /// blur of a 0/1 step ((3 * 0 + 1) / 4 = 0.25 -> 0, 0.75 -> 255) gives
    /// the bytes of no blur at all; with these inputs a matte made without
    /// the blur gives 0, 0, 255, 255 and fails.
    /// Beside the edge: (3 * 0.25 + 0.625) / 4 = 0.34375, t = 0.175,
    /// 0.030625 * 2.65 = 0.081156, * 255 = 20.69, so 21; and
    /// (0.25 + 3 * 0.625) / 4 = 0.53125, t = 0.925, 0.855625 * 1.15 =
    /// 0.983969, * 255 = 250.91, so 251. Away from it 0.25 (at or below
    /// 0.30) is 0 and 0.625 (at or above 0.55) is 255.
    #[test]
    fn a_vertical_and_a_horizontal_step_edge_give_these_bytes() {
        let step = |high: bool| if high { 0.625 } else { 0.25 };
        let across = blurred_matte(&mut plane(W, H, |x, _| step(x >= 128)));
        for (i, &a) in across.iter().enumerate() {
            let want = match i % W {
                ..127 => 0,
                127 => 21,
                128 => 251,
                _ => 255,
            };
            assert_eq!(a, want, "a column edge, texel {i}");
        }
        let down = blurred_matte(&mut plane(W, H, |_, y| step(y >= 72)));
        for (i, &a) in down.iter().enumerate() {
            let want = match i / W {
                ..71 => 0,
                71 => 21,
                72 => 251,
                _ => 255,
            };
            assert_eq!(a, want, "a row edge, texel {i}");
        }
    }

    /// The blur draws through small gaps, its stated cost. A column of 0.0
    /// in a plane of 1.0 blurs to (1 + 2 * 0 + 1) / 4 = 0.5, t = 0.8,
    /// 0.64 * 1.4 = 0.896, * 255 = 228.48, so 228 (its neighbours 0.75,
    /// 255). Two columns of 0.25 in 1.0 each blur to (1 + 2 * 0.25 + 0.25)
    /// / 4 = 0.4375, t = 0.55, 0.3025 * 1.9 = 0.57475, * 255 = 146.56, so
    /// 147 (their neighbours (1 + 2 + 0.25) / 4 = 0.8125, 255). Without
    /// the blur both gaps would be 0.
    #[test]
    fn a_gap_of_one_or_two_texels_is_drawn_through_by_the_blur() {
        let one = blurred_matte(&mut plane(W, H, |x, _| f32::from(u8::from(x != 100))));
        for (i, &a) in one.iter().enumerate() {
            let want = if i % W == 100 { 228 } else { 255 };
            assert_eq!(a, want, "a one-texel gap, texel {i}");
        }
        let two = blurred_matte(&mut plane(W, H, |x, _| {
            if matches!(x, 100 | 101) { 0.25 } else { 1.0 }
        }));
        for (i, &a) in two.iter().enumerate() {
            let want = if matches!(i % W, 100 | 101) { 147 } else { 255 };
            assert_eq!(a, want, "a two-texel gap, texel {i}");
        }
    }

    /// NaN and -inf at the centre of a plane of 1.0 are read as 0.0 there
    /// (the whole matte 255: the centre blurs to (4 * 0 + 12 * 1) / 16 =
    /// 0.75); +inf and 2.0 at the centre of a plane of 0.25 as 1.0 there:
    /// 147 at the centre ((4 * 1 + 12 * 0.25) / 16 = 0.4375, t = 0.55,
    /// 0.57475 * 255 = 146.56), 21 beside it ((2 * 1 + 14 * 0.25) / 16 =
    /// 0.34375, 20.69), 0 at the diagonals ((1 + 15 * 0.25) / 16 =
    /// 0.296875, below 0.30) and elsewhere (0.25). Left as 2.0 the centre
    /// would blur to 0.6875 (255) and its sides to 0.46875 (192).
    #[test]
    fn the_blur_cleans_non_finite_and_out_of_range_values() {
        let (cx, cy) = (100, 50);
        let with = |around: f32, centre: f32| {
            blurred_matte(&mut plane(W, H, |x, y| {
                if (x, y) == (cx, cy) { centre } else { around }
            }))
        };
        let reference = with(1.0, 0.0);
        assert!(reference.iter().all(|&a| a == 255), "premise");
        for centre in [f32::NAN, f32::NEG_INFINITY] {
            assert_eq!(with(1.0, centre), reference, "{centre} in ones");
        }
        let reference = with(0.25, 1.0);
        for (i, &a) in reference.iter().enumerate() {
            let (x, y) = (i % W, i / W);
            let want = match (x.abs_diff(cx), y.abs_diff(cy)) {
                (0, 0) => 147,
                (0, 1) | (1, 0) => 21,
                _ => 0,
            };
            assert_eq!(a, want, "({x}, {y})");
        }
        for centre in [f32::INFINITY, 2.0] {
            assert_eq!(with(0.25, centre), reference, "{centre} in 0.25");
        }
    }

    /// A plane of -0.0 comes out of the blur as +0.0, bit for bit: the
    /// cleaning makes every value at or below zero +0.0, so that the
    /// maximum and minimum of the shaping never choose between the two
    /// zeros and equal planes are equal bit for bit. (Through the blur
    /// alone -0.0 would stay: (-0 + 2 * -0 + -0) * 0.25 is -0.0.)
    #[test]
    fn the_cleaning_makes_negative_zero_positive() {
        let mut p = vec![-0.0_f32; 9];
        blur_probabilities(&mut p, 3, 3);
        assert!(p.iter().all(|v| v.to_bits() == 0), "{p:?}");
    }

    // --- The closing and the erosion ---

    /// `close_then_erode` written the plain way: the canonical cleaning,
    /// then a 3 x 3 maximum, a 3 x 3 minimum and a 3 x 3 minimum, each
    /// into a fresh plane, each texel `pick` over the up to nine texels
    /// that exist around it.
    fn plain_close_then_erode(input: &[f32], width: usize, height: usize) -> Vec<f32> {
        let mut plane: Vec<f32> = input
            .iter()
            .map(|&v| if v > 0.0 { v.min(1.0) } else { 0.0 })
            .collect();
        let picks: [fn(f32, f32) -> f32; 3] = [f32::max, f32::min, f32::min];
        for pick in picks {
            let mut next = vec![0.0_f32; width * height];
            for y in 0..height {
                for x in 0..width {
                    let mut v = plane[y * width + x];
                    for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                        for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                            v = pick(v, plane[ny * width + nx]);
                        }
                    }
                    next[y * width + x] = v;
                }
            }
            plane = next;
        }
        plane
    }

    /// The bits of `plane`, so that planes compare bit for bit.
    fn bits(plane: &[f32]) -> Vec<u32> {
        plane.iter().map(|v| v.to_bits()).collect()
    }

    /// A plane and its size: mostly up to 8 x 8 (1 x 1, 1 x n and n x 1
    /// among them), about one case in thirty at a kind's size; texels from
    /// a small set so that shapes and blocks occur, with -0.0, NaN, the
    /// infinities and values outside [0, 1].
    fn any_plane() -> impl Strategy<Value = (usize, usize, Vec<f32>)> {
        let values = prop::sample::select(vec![
            0.0_f32,
            -0.0,
            1.0,
            0.5,
            0.25,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            2.0,
            -1.0,
        ]);
        let size = prop_oneof![
            30 => (1_usize..=8, 1_usize..=8),
            1 => prop::sample::select(vec![(256_usize, 144_usize), (256, 256)]),
        ];
        size.prop_flat_map(move |(w, h)| {
            (
                Just(w),
                Just(h),
                prop::collection::vec(values.clone(), w * h),
            )
        })
    }

    proptest! {
        /// In place, `close_then_erode` is the plain definition, bit for bit.
        #[test]
        fn the_closing_and_erosion_match_the_plain_definition((w, h, input) in any_plane()) {
            let mut p = input.clone();
            close_then_erode(&mut p, w, h);
            prop_assert_eq!(bits(&p), bits(&plain_close_then_erode(&input, w, h)));
        }
    }

    /// A single one in zeros, at (1, 1) and in each corner, is the plain
    /// definition's too: neither pass may count the outside as a texel.
    #[test]
    fn a_single_one_matches_the_plain_definition() {
        let (w, h) = (5, 4);
        for at in [(1, 1), (0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            let input = plane(w, h, |x, y| f32::from(u8::from((x, y) == at)));
            let mut p = input.clone();
            close_then_erode(&mut p, w, h);
            assert_eq!(
                bits(&p),
                bits(&plain_close_then_erode(&input, w, h)),
                "{at:?}"
            );
        }
    }

    /// A 0/1 plane of `width` x `height` that is 1 where `one(x, y)`.
    fn ones_where(width: usize, height: usize, one: impl Fn(usize, usize) -> bool) -> Vec<f32> {
        plane(width, height, |x, y| f32::from(u8::from(one(x, y))))
    }

    /// `close_then_erode` of `input`, a `width` x `height` plane.
    fn shaped(mut input: Vec<f32>, width: usize, height: usize) -> Vec<f32> {
        close_then_erode(&mut input, width, height);
        input
    }

    /// On a 12 x 10 plane: the rectangle x 3..=8, y 2..=7 is closed to
    /// itself (its 3 x 3 maximum, x 2..=9, y 1..=8, shrinks back) and
    /// eroded to x 4..=7, y 3..=6. Ones where x >= 6 and y >= 5 reach the
    /// right column and the bottom row: closed to themselves, eroded to
    /// x >= 7 and y >= 6, so they keep that column and row (the border
    /// repeats; only the inner sides move). A plane of ones stays ones,
    /// of zeros zeros, and a single one in a corner is gone.
    #[test]
    fn the_erosion_takes_one_texel_all_round_and_keeps_the_frames_edge() {
        let (w, h) = (12, 10);
        let rectangle =
            |x0, x1, y0, y1| move |x, y| (x0..=x1).contains(&x) && (y0..=y1).contains(&y);
        assert_eq!(
            shaped(ones_where(w, h, rectangle(3, 8, 2, 7)), w, h),
            ones_where(w, h, rectangle(4, 7, 3, 6))
        );
        assert_eq!(
            shaped(ones_where(w, h, |x, y| x >= 6 && y >= 5), w, h),
            ones_where(w, h, |x, y| x >= 7 && y >= 6)
        );
        assert_eq!(shaped(vec![1.0; w * h], w, h), vec![1.0; w * h]);
        assert_eq!(shaped(vec![0.0; w * h], w, h), vec![0.0; w * h]);
        assert_eq!(
            shaped(ones_where(w, h, |x, y| (x, y) == (0, 0)), w, h),
            vec![0.0; w * h]
        );
    }

    /// On zeros at the landscape size: a one-texel line (row 50, x
    /// 100..=120) and a two-texel bar (rows 50..=51) are gone (the closing
    /// gives them back, the erosion's window always reaches a zero row);
    /// a three-texel bar (rows 50..=52, x 100..=110) leaves row 51, x
    /// 101..=109. Through the blur and the bounds (0.30, 0.55): along the
    /// line's interior (1 + 2 + 1) / 4 = 1 across, (0 + 2 * 1 + 0) / 4 =
    /// 0.5 down, t = 0.8, 0.64 * 1.4 = 0.896, * 255 = 228.48, so 228; at
    /// its two end texels (0 + 2 + 1) / 4 = 0.75 across, 2 * 0.75 / 4 =
    /// 0.375 down, t = 0.3, 0.09 * 2.4 = 0.216, * 255 = 55.08, so 55; rows
    /// 50 and 52 beside it 0.25 at most, and x 100 and 110 on row 51
    /// 0.25 * 2 / 4 = 0.125: both at or below 0.30, so 0.
    #[test]
    fn bars_up_to_two_texels_go_and_three_leave_one() {
        let bar = |y0, y1| move |x, y| (100..=120).contains(&x) && (y0..=y1).contains(&y);
        assert_eq!(
            shaped(ones_where(W, H, bar(50, 50)), W, H),
            vec![0.0; W * H]
        );
        assert_eq!(
            shaped(ones_where(W, H, bar(50, 51)), W, H),
            vec![0.0; W * H]
        );
        let three = |x: usize, y| (100..=110).contains(&x) && (50..=52).contains(&y);
        let mut p = shaped(ones_where(W, H, three), W, H);
        assert_eq!(
            p,
            ones_where(W, H, |x, y| y == 51 && (101..=109).contains(&x))
        );
        let matte = blurred_matte(&mut p);
        for (i, &a) in matte.iter().enumerate() {
            let want = match (i % W, i / W) {
                (102..=108, 51) => 228,
                (101 | 109, 51) => 55,
                _ => 0,
            };
            assert_eq!(a, want, "texel {i}");
        }
    }

    /// In ones on a 16 x 12 plane: a dip of 0.2 at (5, 5) and a 2 x 2 of
    /// zeros at x, y 5..=6 are filled by the maximum (every window there
    /// reaches a one) and stay ones, 255 through the blur and the bounds.
    /// A column of zeros one or two texels wide (x 5, or x 5..=6) is filled
    /// the same way. One three wide (x 5..=7) keeps x 6 through the
    /// maximum, x 5..=7 through the minimum and comes out of the erosion
    /// five wide, x 4..=8: the stated cost of the closing's other side.
    #[test]
    fn the_closing_fills_small_dips_and_gaps_before_the_erosion() {
        let (w, h) = (16, 12);
        let dip = plane(w, h, |x, y| if (x, y) == (5, 5) { 0.2 } else { 1.0 });
        let square = ones_where(w, h, |x, y| !((5..=6).contains(&x) && (5..=6).contains(&y)));
        for input in [dip, square] {
            let mut p = shaped(input, w, h);
            assert_eq!(p, vec![1.0; w * h]);
            blur_probabilities(&mut p, w, h);
            let mut alpha = vec![0_u8; w * h];
            matte_alpha(&p, &mut alpha, smoothstep_bounds(SegmenterKind::Landscape));
            assert!(alpha.iter().all(|&a| a == 255));
        }
        for gap in [5..=5, 5..=6] {
            let input = ones_where(w, h, |x, _| !gap.contains(&x));
            assert_eq!(shaped(input, w, h), vec![1.0; w * h], "{gap:?}");
        }
        let three = ones_where(w, h, |x, _| !(5..=7).contains(&x));
        assert_eq!(
            shaped(three, w, h),
            ones_where(w, h, |x, _| !(4..=8).contains(&x))
        );
    }

    /// A 24 x 24 plane with a band at 45 degrees: the texels with
    /// 1 <= x - y <= `k`, `k` of them in each row (about k / 1.41 across).
    /// Row 12 is three passes away from every border, so only the band
    /// counts there.
    fn diagonal_band(k: usize, band: f32, rest: f32) -> Vec<f32> {
        let in_band = move |x: usize, y: usize| (1..=k).contains(&x.wrapping_sub(y));
        plane(24, 24, move |x, y| if in_band(x, y) { band } else { rest })
    }

    /// How many texels of row 12 of a shaped 24 x 24 plane hold `value`.
    fn in_row_twelve(input: Vec<f32>, value: f32) -> usize {
        shaped(input, 24, 24)[12 * 24..13 * 24]
            .iter()
            .filter(|&&v| v == value)
            .count()
    }

    /// The 3 x 3 window around a texel at d = x - y reaches the texels at
    /// d - 2 to d + 2 (its corners (x + 1, y - 1) and (x - 1, y + 1)), so
    /// along a 45-degree band a pass reaches two texels each way in a row.
    /// A band of zeros at 1 <= d <= 4 in ones: the maximum keeps a zero
    /// only where d - 2..=d + 2 lies in 1..=4, which is nowhere (it needs
    /// five), so the closing fills it and the erosion of ones is ones:
    /// none in row 12. At 1 <= d <= 5: the maximum keeps d = 3 alone, the
    /// minimum spreads it back to 1..=5, and the erosion to -1..=7: nine
    /// zeros in row 12 (x 11..=19). Along a row or column the same closing
    /// fills two texels and leaves a third.
    #[test]
    fn a_diagonal_gap_fills_up_to_four_texels_a_row() {
        assert_eq!(in_row_twelve(diagonal_band(4, 0.0, 1.0), 0.0), 0);
        assert_eq!(in_row_twelve(diagonal_band(5, 0.0, 1.0), 0.0), 9);
    }

    /// A band of ones at 1 <= d <= `k` (d = x - y) on zeros: the maximum
    /// grows it to -1..=k + 2 (every window there reaches a one two texels
    /// along), the minimum takes it back to 1..=k, and the erosion keeps a
    /// one only where d - 2..=d + 2 lies in 1..=k: 3..=k - 2, so k - 4
    /// texels a row. Four: none in row 12; five: one (d = 3); six: two
    /// (d = 3, 4).
    #[test]
    fn a_diagonal_bar_goes_up_to_four_texels_a_row() {
        assert_eq!(in_row_twelve(diagonal_band(4, 1.0, 0.0), 1.0), 0);
        assert_eq!(in_row_twelve(diagonal_band(5, 1.0, 0.0), 1.0), 1);
        assert_eq!(in_row_twelve(diagonal_band(6, 1.0, 0.0), 1.0), 2);
    }

    /// The cleaning comes before the maximum and minimum, asserted on
    /// `close_then_erode`'s own output (the blur would clean again), on a
    /// 12 x 12 plane with a 3 x 3 block at x, y 5..=7:
    /// (i) NaN in ones: cleaned first it is a 3 x 3 of zeros, which the
    /// maximum keeps at its centre (6, 6), the minimum spreads back to
    /// 3 x 3 and the erosion widens to 5 x 5 (x, y 4..=8); cleaned after,
    /// the maximum and minimum would pass the NaN by and the block come
    /// out ones. (ii) 2.0 and +inf in zeros: a 3 x 3 of 1.0, closed to
    /// itself, eroded to exactly 1.0 at (6, 6). (iii) -1.0 and -inf in
    /// ones: as (i). (iv) A plane of NaN: zeros.
    #[test]
    fn the_shaping_cleans_before_its_extremes() {
        let n = 12;
        let block = |x: usize, y| (5..=7).contains(&x) && (5..=7).contains(&y);
        let five = ones_where(n, n, |x: usize, y| {
            !((4..=8).contains(&x) && (4..=8).contains(&y))
        });
        for inside in [f32::NAN, -1.0, f32::NEG_INFINITY] {
            let input = plane(n, n, |x, y| if block(x, y) { inside } else { 1.0 });
            assert_eq!(bits(&shaped(input, n, n)), bits(&five), "{inside} in ones");
        }
        let centre = ones_where(n, n, |x, y| (x, y) == (6, 6));
        for inside in [2.0, f32::INFINITY] {
            let input = plane(n, n, |x, y| if block(x, y) { inside } else { 0.0 });
            assert_eq!(
                bits(&shaped(input, n, n)),
                bits(&centre),
                "{inside} in zeros"
            );
        }
        let nan = shaped(vec![f32::NAN; n * n], n, n);
        assert_eq!(bits(&nan), vec![0_u32; n * n]);
    }

    // --- The matte thread ---

    thread_local! {
        /// Set on a thread that runs `run`: the code right after a run that
        /// answered panics, to pin how far the step's catch reaches.
        static PANIC_AFTER_RUN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub(super) fn panic_if_asked() {
        if PANIC_AFTER_RUN.with(std::cell::Cell::get) {
            panic!("the test seam's panic after a run");
        }
    }

    /// How long a test waits for the matte thread before it fails.
    const GUARD: Duration = Duration::from_secs(10);

    /// The fake segmenter's shared script and counts.
    #[derive(Default)]
    struct Script {
        /// Each build's answer in turn; `Ok` once they run out.
        builds: std::collections::VecDeque<Result<(), StageError>>,
        /// Each run's answer in turn; probabilities of 1.0 once they run
        /// out. `Ok(None)` answers without writing the probabilities.
        runs: std::collections::VecDeque<Result<Option<f32>, StageError>>,
        built: usize,
        alive: usize,
        /// Whether the probabilities were all zero as each run began.
        zero_on_entry: Vec<bool>,
        /// Each build's kind in turn; landscape once they run out.
        kinds: std::collections::VecDeque<SegmenterKind>,
        /// The build (counted from 1) that panics, if any.
        panics_at_build: Option<usize>,
        /// A multiclass segmenter's run writes this, by index, in place of
        /// the run's script: outputs that are not uniform, per kind.
        multiclass_pattern: Option<fn(usize) -> f32>,
        /// A landscape segmenter's run writes this, by index over the whole
        /// buffer (its kind's part and past it), in place of the run's
        /// script.
        landscape_pattern: Option<fn(usize) -> f32>,
        /// A multiclass segmenter's next run panics.
        multiclass_run_panics: bool,
        /// When set, each drop records these flags' `waits()` in
        /// `waits_at_drop`.
        flags: Option<Arc<Flags>>,
        waits_at_drop: Vec<bool>,
    }

    type Shared = Arc<Mutex<Script>>;

    struct Fake(Shared, SegmenterKind);

    impl Drop for Fake {
        fn drop(&mut self) {
            let mut script = super::super::lock(&self.0);
            script.alive -= 1;
            if let Some(waits) = script.flags.as_ref().map(|flags| flags.waits()) {
                script.waits_at_drop.push(waits);
            }
        }
    }

    impl Segment for Fake {
        fn segment(&mut self, _: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
            let mut script = super::super::lock(&self.0);
            script.zero_on_entry.push(all(probabilities, 0.0));
            if self.1 == SegmenterKind::Multiclass {
                if std::mem::take(&mut script.multiclass_run_panics) {
                    drop(script);
                    panic!("the fake multiclass run panics");
                }
                if let Some(pattern) = script.multiclass_pattern {
                    for (i, p) in probabilities.iter_mut().enumerate() {
                        *p = pattern(i);
                    }
                    return Ok(());
                }
            }
            if self.1 == SegmenterKind::Landscape
                && let Some(pattern) = script.landscape_pattern
            {
                for (i, p) in probabilities.iter_mut().enumerate() {
                    *p = pattern(i);
                }
                return Ok(());
            }
            if let Some(p) = script.runs.pop_front().unwrap_or(Ok(Some(1.0)))? {
                probabilities.fill(p);
            }
            // `Ok(None)` breaks `Segment::segment`'s contract on purpose, to
            // show what a forget leaves behind.
            Ok(())
        }

        fn kind(&self) -> SegmenterKind {
            self.1
        }
    }

    const RETRY: StageError = StageError {
        stage: garim_core::Stage::Segment,
        recovery: Recovery::Retry,
    };

    fn error(recovery: Recovery) -> StageError {
        StageError {
            stage: garim_core::Stage::Segment,
            recovery,
        }
    }

    /// A link with its own halt flags.
    fn link() -> Arc<MatteLink> {
        let halt = Arc::new(Mutex::new(Halt {
            inference_done: false,
            matte_done: false,
        }));
        Arc::new(MatteLink::new(halt, Arc::new(Condvar::new())).unwrap())
    }

    /// Runs `run` on a thread of its own, with the test seam set when
    /// `panic_after_run`, and no preparation slot.
    fn start(
        link: &Arc<MatteLink>,
        script: &Shared,
        panic_after_run: bool,
    ) -> std::thread::JoinHandle<MatteBuffers> {
        start_with_slot(link, script, panic_after_run, None)
    }

    /// The flags of a loop of a fresh source whose choice allows the
    /// multiclass model, the effect on.
    fn wanted_flags() -> Arc<Flags> {
        let flags = Arc::new(Flags::new(
            Arc::new(Preparing::new()),
            Arc::new(SegmenterChoice::new(SegmenterKind::Multiclass)),
        ));
        flags.set_wanted(true);
        flags
    }

    /// A slot holding a ready multiclass fake of `script`.
    fn ready_slot(script: &Shared) -> Arc<PreparedSlot<Fake>> {
        let slot = Arc::new(PreparedSlot::new(wanted_flags()));
        super::super::lock(script).alive += 1;
        slot.put(Fake(Arc::clone(script), SegmenterKind::Multiclass));
        assert!(slot.flags.waits(), "premise: ready");
        slot
    }

    /// As [`start`], with the loop's preparation slot.
    fn start_with_slot(
        link: &Arc<MatteLink>,
        script: &Shared,
        panic_after_run: bool,
        slot: Option<Arc<PreparedSlot<Fake>>>,
    ) -> std::thread::JoinHandle<MatteBuffers> {
        let (link, script) = (Arc::clone(link), Arc::clone(script));
        std::thread::spawn(move || {
            PANIC_AFTER_RUN.with(|seam| seam.set(panic_after_run));
            let make = || {
                let mut shared = super::super::lock(&script);
                shared.built += 1;
                if shared.panics_at_build == Some(shared.built) {
                    drop(shared);
                    panic!("the fake segmenter's build panics");
                }
                shared.builds.pop_front().unwrap_or(Ok(()))?;
                shared.alive += 1;
                let kind = shared.kinds.pop_front().unwrap_or(SegmenterKind::Landscape);
                Ok(Fake(Arc::clone(&script), kind))
            };
            let slot = slot.as_deref();
            let _done = MatteDone(&link, slot);
            let clock = stepping_clock(0, 0);
            run(&link, make, MatteBuffers::new().unwrap(), slot, &clock)
        })
    }

    /// Waits until `done` holds for the mail.
    fn wait_until(link: &MatteLink, done: impl Fn(&Mail) -> bool) {
        let mail = super::super::lock(&link.mailbox.mail);
        let (_mail, wait) = link
            .mailbox
            .changed
            .wait_timeout_while(mail, GUARD, |mail| !done(mail))
            .unwrap();
        assert!(!wait.timed_out(), "the matte thread did not answer");
    }

    /// Posts an input for `at` and waits for its step's report, which it
    /// reads (so an unread failure holds nothing back). Returns the report
    /// and the box it posted.
    fn step(link: &MatteLink, at: FrameStamp) -> (Report, *const f32) {
        step_kind(link, at, SegmenterKind::Landscape)
    }

    /// As [`step`], for an input of `kind`.
    fn step_kind(link: &MatteLink, at: FrameStamp, kind: SegmenterKind) -> (Report, *const f32) {
        let mut own = input_of(0.5);
        let posted = own.as_ptr();
        assert!(
            post_kind(&link.mailbox, &mut own, at, kind),
            "premise: posted"
        );
        wait_until(link, |mail| {
            mail.waiting.is_none() && mail.in_flight.is_none() && mail.report != Report::default()
        });
        (link.mailbox.section(|desk| desk.take_report()), posted)
    }

    /// The waiting box straight after a take, which is the matte thread's
    /// former own box: its pointer and whether it is all zero.
    fn waiting_box(link: &MatteLink) -> (*const f32, bool) {
        let mail = super::super::lock(&link.mailbox.mail);
        (mail.waiting_box.as_ptr(), all(&mail.waiting_box, 0.0))
    }

    fn stop(link: &MatteLink, thread: std::thread::JoinHandle<MatteBuffers>) -> MatteBuffers {
        link.mailbox.stop();
        let buffers = thread.join().unwrap();
        assert!(super::super::lock(&link.halt).matte_done);
        assert!(link.mailbox.section(|desk| desk.ended()));
        buffers
    }

    /// After a build, a success and each failure kind, the box the thread
    /// hands back at its next take (the waiting box right after the take)
    /// is the box it ran, all zero: it held no picture while it waited.
    #[test]
    fn the_matte_thread_holds_no_picture_while_it_waits() {
        let link = link();
        let script = Shared::default();
        {
            let mut script = super::super::lock(&script);
            // Run 1 answers; 2 to 4 fail (Retry keeps the segmenter;
            // Restart and Fatal drop it, so each is followed by a build);
            // the third build fails, and the fourth answers.
            script
                .runs
                .extend([Ok(Some(1.0)), Err(RETRY), Err(error(Recovery::Restart))]);
            script.runs.push_back(Err(error(Recovery::Fatal)));
            script.builds.extend([Ok(()), Ok(()), Err(RETRY)]);
        }
        let thread = start(&link, &script, false);
        let expected = [
            Outcome::Built,
            Outcome::Ran,
            Outcome::Failed(FailureKind::Retry),
            Outcome::Failed(FailureKind::Restart),
            Outcome::Built,
            Outcome::Failed(FailureKind::Fatal),
            Outcome::Failed(FailureKind::Build),
            Outcome::Built,
        ];
        let mut before: Option<*const f32> = None;
        for (sequence, want) in (1..).zip(expected) {
            let (report, posted) = step(&link, stamp(1, sequence));
            if let Some(ran) = before {
                let (taken_back, zero) = waiting_box(&link);
                assert_eq!(taken_back, ran, "step {sequence}: the box swapped back");
                assert!(zero, "step {sequence}: the former own box is zero");
            }
            let got = match report {
                Report { built: Some(_), .. } => Outcome::Built,
                Report {
                    failure: Some(f), ..
                } => Outcome::Failed(f.kind),
                _ => Outcome::Ran,
            };
            assert_eq!(got, want, "step {sequence}");
            before = Some(posted);
        }
        let buffers = stop(&link, thread);
        assert!(all(&buffers.own, 0.0));
    }

    /// A run of 1.0 everywhere, then one period later a run of 0.45: the
    /// second matte is exactly the smoothstep of 0.45 (a constant plane
    /// blurs to itself; t = 0.6, 0.36 * 1.8 = 0.648, * 255 = 165.24, so
    /// 165 everywhere), so nothing of the earlier run weighs in it.
    #[test]
    fn a_matte_is_made_from_its_own_frames_probabilities_whatever_came_before() {
        let link = link();
        let script = Shared::default();
        super::super::lock(&script)
            .runs
            .extend([Ok(Some(1.0)), Ok(Some(0.45))]);
        let thread = start(&link, &script, false);
        assert!(step(&link, stamp(1, 1)).0.built.is_some(), "premise: built");
        assert_eq!(step(&link, stamp(1, 2)).0.successes, [1, 0]);
        assert_eq!(step(&link, stamp(1, 3)).0.successes, [1, 0]);
        let mut out = empty_pair();
        assert_eq!(link.store.copy_for(stamp(1, 3), &mut out), Some(0));
        assert_eq!(out[0].stamp(), Some(stamp(1, 3)));
        assert_eq!(out[0].alpha(), vec![165_u8; SegmenterKind::Landscape.len()]);
        stop(&link, thread);
    }

    /// Two inputs of one generation with the same capture time each make
    /// their matte: the frame of the second is given the second's.
    #[test]
    fn two_inputs_with_equal_capture_time_each_make_their_matte() {
        const AT: u64 = 1_000_000_000;
        let link = link();
        let script = Shared::default();
        super::super::lock(&script)
            .runs
            .extend([Ok(Some(1.0)), Ok(Some(0.0))]);
        let thread = start(&link, &script, false);
        let built = step(&link, stamp_at(1, 1, AT - 33_333_333)).0;
        assert!(built.built.is_some(), "premise: built");
        assert_eq!(step(&link, stamp_at(1, 2, AT)).0.successes, [1, 0]);
        assert_eq!(step(&link, stamp_at(1, 3, AT)).0.successes, [1, 0]);
        let mut out = empty_pair();
        assert_eq!(link.store.copy_for(stamp_at(1, 3, AT), &mut out), Some(0));
        assert_eq!(out[0].stamp(), Some(stamp_at(1, 3, AT)));
        assert!(out[0].alpha().iter().all(|&a| a == 0), "the second's matte");
        stop(&link, thread);
    }

    /// The seam's panic after a run that answered is caught as `Panic`, a
    /// counted failure, and the segmenter is dropped.
    #[test]
    fn a_panic_in_making_the_matte_is_a_counted_failure() {
        let link = link();
        let script = Shared::default();
        let thread = start(&link, &script, true);
        assert_eq!(step(&link, stamp(1, 1)).0.built, Some(stamp(1, 1)));
        let report = step(&link, stamp(1, 2)).0;
        assert_eq!(
            report.failure,
            Some(Failure {
                kind: FailureKind::Panic,
                stamp: stamp(1, 2),
                segmenter: SegmenterKind::Landscape,
            })
        );
        assert_eq!(report.successes, [0, 0]);
        assert_eq!(super::super::lock(&script).alive, 0, "dropped");
        let buffers = stop(&link, thread);
        assert!(all(&buffers.own, 0.0), "no picture kept after the panic");
        assert!(all(&buffers.probabilities, 0.0));
        assert!(buffers.work.iter().all(|matte| matte.stamp().is_none()));
    }

    #[test]
    fn drop_all_zeroes_the_probabilities_and_the_working_matte() {
        let link = link();
        let script = Shared::default();
        let thread = start(&link, &script, false);
        step(&link, stamp(1, 1));
        assert_eq!(step(&link, stamp(1, 2)).0.successes, [1, 0]);
        assert!(
            link.store
                .copy_for(stamp(1, 2), &mut empty_pair())
                .is_some(),
            "premise"
        );
        link.mailbox.section(|desk| desk.drop_all());
        // The next input is built, not run: the drop came first and the
        // build writes neither.
        assert_eq!(step(&link, stamp(1, 3)).0.built, Some(stamp(1, 3)));
        assert_eq!(super::super::lock(&script).built, 2);
        assert_eq!(super::super::lock(&script).alive, 1);
        let buffers = stop(&link, thread);
        assert!(all(&buffers.probabilities, 0.0), "probabilities");
        for matte in &buffers.work {
            assert_eq!(matte.stamp(), None, "working matte");
            assert!(matte.alpha().iter().all(|&a| a == 0));
        }
    }

    /// A forget zeroes the probabilities (the next run finds them zero, so
    /// a run that answers without writing makes no outline of an earlier
    /// frame) and keeps the segmenter (no build).
    #[test]
    fn forget_zeroes_the_probabilities_and_the_working_matte_and_keeps_the_segmenter() {
        let link = link();
        let script = Shared::default();
        // The third run writes no probabilities: its matte is made from
        // what the forget left.
        super::super::lock(&script)
            .runs
            .extend([Ok(Some(1.0)), Ok(None)]);
        let thread = start(&link, &script, false);
        step(&link, stamp(1, 1));
        assert_eq!(step(&link, stamp(1, 2)).0.successes, [1, 0]);
        link.mailbox.section(|desk| desk.forget());
        assert_eq!(
            step(&link, stamp(1, 3)).0.successes,
            [1, 0],
            "run, not built"
        );
        {
            let script = super::super::lock(&script);
            assert_eq!((script.built, script.alive), (1, 1), "the segmenter kept");
            assert_eq!(script.zero_on_entry, [true, true], "probabilities zeroed");
        }
        let buffers = stop(&link, thread);
        assert_eq!(buffers.work[0].stamp(), Some(stamp(1, 3)));
        assert!(
            buffers.work[0].alpha().iter().all(|&a| a == 0),
            "no outline from before the forget"
        );
    }

    // --- Two kinds ---

    /// A take records the posted kind, and the step builds only for a
    /// landscape input while the thread holds no segmenter: a multiclass
    /// input is never a build (its segmenter comes from the slot).
    #[test]
    fn a_build_is_only_ever_a_landscape_input() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        let mut own = input_of(0.0);
        for (sequence, kind, holds, build) in [
            (1, SegmenterKind::Multiclass, false, false),
            (2, SegmenterKind::Multiclass, true, false),
            (3, SegmenterKind::Landscape, false, true),
            (4, SegmenterKind::Landscape, true, false),
        ] {
            let mut input = input_of(1.0);
            assert!(post_kind(&mailbox, &mut input, stamp(1, sequence), kind));
            let next = mailbox.try_next(&mut own, &store, holds);
            assert!(
                matches!(next, Some(Next::Input { kind: taken, .. }) if taken == kind),
                "{next:?}"
            );
            let in_flight = mailbox.section(|desk| desk.in_flight()).unwrap();
            assert_eq!(
                (in_flight.kind, in_flight.build),
                (kind, build),
                "{sequence}"
            );
            mailbox.finish(Outcome::Ran);
        }
    }

    /// One unread report holding a landscape run and a multiclass run (a
    /// switch between two reads) counts each by its kind.
    #[test]
    fn successes_are_counted_by_the_kind_that_ran() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        let mut own = input_of(0.0);
        for (sequence, kind) in [
            (1, SegmenterKind::Landscape),
            (2, SegmenterKind::Multiclass),
            (3, SegmenterKind::Multiclass),
        ] {
            let mut input = input_of(1.0);
            assert!(post_kind(&mailbox, &mut input, stamp(1, sequence), kind));
            assert!(mailbox.try_next(&mut own, &store, true).is_some());
            mailbox.finish(Outcome::Ran);
        }
        let report = mailbox.section(|desk| desk.take_report());
        assert_eq!(report.successes, [1, 2]);
    }

    /// A multiclass input meeting an empty slot is "not ready": the step
    /// touches nothing it holds, and the report says so.
    #[test]
    fn a_multiclass_input_with_an_empty_slot_is_not_ready_and_keeps_what_is_held() {
        let store = MatteStore::new().unwrap();
        let script = Shared::default();
        super::super::lock(&script).alive = 1;
        let mut segmenter = Some(Fake(Arc::clone(&script), SegmenterKind::Landscape));
        let mut buffers = MatteBuffers::new().unwrap();
        let slot = PreparedSlot::new(wanted_flags());
        let mut make = || -> Result<Fake, StageError> { panic!("not a build") };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            buffers: &mut buffers,
            slot: Some(&slot),
            clock: &stepping_clock(0, 0),
            runs: &RunTimes::default(),
        };
        let input = (stamp(1, 2), SegmenterKind::Multiclass);
        let outcome = taken.step(&store, &mut make, input, store.count());
        assert_eq!(outcome, Outcome::NotReady);
        assert_eq!(
            segmenter.as_ref().map(Segment::kind),
            Some(SegmenterKind::Landscape)
        );
        let mailbox = Mailbox::new();
        let mut own = input_of(1.0);
        assert!(post_kind(
            &mailbox,
            &mut own,
            stamp(1, 2),
            SegmenterKind::Multiclass
        ));
        assert!(mailbox.try_next(&mut input_of(0.0), &store, true).is_some());
        mailbox.finish(Outcome::NotReady);
        let report = mailbox.section(|desk| desk.take_report());
        assert!(report.not_ready && report.failure.is_none(), "{report:?}");
    }

    /// At a multiclass input the ready segmenter is taken from the slot
    /// and that very input runs in the same step: a success of the
    /// multiclass kind, no build, the slot emptied, the landscape one gone.
    #[test]
    fn a_multiclass_input_takes_the_ready_segmenter_and_runs_it_in_that_step() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        assert!(step(&link, stamp(1, 1)).0.built.is_some(), "premise");
        assert_eq!(step(&link, stamp(1, 2)).0.successes, [1, 0]);
        let switched = step_kind(&link, stamp(1, 3), SegmenterKind::Multiclass).0;
        assert_eq!((switched.built, switched.successes), (None, [0, 1]));
        assert!(!slot.flags.waits() && slot.take().is_none());
        {
            let script = super::super::lock(&script);
            assert_eq!((script.built, script.alive), (1, 1), "one built, one alive");
        }
        let mut out = empty_pair();
        assert_eq!(link.store.copy_for(stamp(1, 3), &mut out), Some(1));
        stop(&link, thread);
    }

    /// A column edge in the landscape kind's part, 0.25 below column 128
    /// and 0.625 from it on; 0.25 past the part. Not 0 and 1: their blur
    /// under (0.30, 0.55) gives the bytes of no blur (see
    /// `a_vertical_and_a_horizontal_step_edge_give_these_bytes`).
    fn landscape_edge(i: usize) -> f32 {
        if i < SegmenterKind::Landscape.len() && i % SEGMENT_WIDTH >= 128 {
            0.625
        } else {
            0.25
        }
    }

    /// [`landscape_edge`] with 1.0 past the landscape kind's part. A blur
    /// that read one row past the shaped plane (the step at column 129)
    /// would give row 143, columns 126 to 131, 147, 147, 236, 255, 255,
    /// 255 in place of 0, 0, 21, 251, 255, 255:
    /// (0.25 + 2 * 0.25 + 1) / 4 = 0.4375, 146.56; and
    /// (0.34375 + 2 * 0.34375 + 1) / 4 = 0.5078125, t = 0.83125,
    /// 0.690977 * 1.3375 = 0.924182, times 255 = 235.67.
    fn landscape_edge_ones_past(i: usize) -> f32 {
        if i < SegmenterKind::Landscape.len() {
            landscape_edge(i)
        } else {
            1.0
        }
    }

    /// The matte of [`landscape_edge`] shaped and blurred, by hand. The
    /// closing gives the step back where it was (the maximum moves it to
    /// column 127, the minimum back to 128); the erosion moves it to 129:
    /// 0.25 up to column 128, 0.625 from 129 on, in every row. The blur
    /// across: column 128 (0.25 + 2 * 0.25 + 0.625) / 4 = 0.34375, t =
    /// 0.175, 0.030625 * 2.65 = 0.081156, * 255 = 20.69, so 21; column 129
    /// (0.25 + 2 * 0.625 + 0.625) / 4 = 0.53125, t = 0.925, 0.855625 *
    /// 1.15 = 0.983969, * 255 = 250.91, so 251; 0.25 (0) before and 0.625
    /// (255) after; the pass down changes nothing (every column is
    /// constant).
    fn landscape_edge_bytes() -> Vec<u8> {
        (0..SegmenterKind::Landscape.len())
            .map(|i| match i % SEGMENT_WIDTH {
                ..128 => 0,
                128 => 21,
                129 => 251,
                _ => 255,
            })
            .collect()
    }

    /// The multiclass kind's pattern (256 x 256), 0.25 for the background
    /// and 0.625 for the person: in columns 64 on, a column edge over
    /// every row (the person from column 192 on); in columns below 64, a
    /// row edge near the bottom (the person from row 254 on). The row edge
    /// lies past the landscape kind's 144 rows, so a blur over those only
    /// leaves it unblurred.
    fn multiclass_edges(i: usize) -> f32 {
        let (x, y) = (i % 256, i / 256);
        let person = if x < 64 { y >= 254 } else { x >= 192 };
        if person { 0.625 } else { 0.25 }
    }

    /// The matte of [`multiclass_edges`] shaped and blurred, by hand.
    /// The shaping: the maximum makes the person x >= 191 or (x <= 64 and
    /// y >= 253); the minimum gives back the pattern (x >= 192, or x <= 63
    /// and y >= 254; the bottom row repeating itself keeps row 255); the
    /// erosion leaves x >= 193, and of the band row 255 alone, columns 0
    /// to 62 (row 254 and column 63 each have a background neighbour).
    /// Each blurred value is (a * 0.25 + (16 - a) * 0.625) / 16 for the
    /// count a, in sixteenths of the kernel, of background texels under
    /// it: a = 16: 0.25 -> 0; a = 15: 0.2734375 -> 0 (below 0.30); a = 13:
    /// 0.3203125, t = 0.08125, 0.0066016 * 2.8375 = 0.018732, * 255 =
    /// 4.78, so 5; a = 12: 0.34375 -> 21 (20.69); a = 7: 0.4609375,
    /// t = 0.64375, 0.414414 * 1.7125 = 0.709684, * 255 = 180.97, so 181;
    /// a = 4: 0.53125 -> 251 (250.91); a = 0: 0.625 -> 255.
    /// The column edge, in every row: column 192 a = 1 + 2 = 3 quarters
    /// across, 12, 21; column 193 a = 1 quarter, 4, 251; 255 from 194.
    /// The band: across, row 255 holds 4 quarters of person up to column
    /// 61, 3 at 62 (its right neighbour 63 is background), 1 at 63, 0 from
    /// 64; rows above it none. Down, row 255 weighs row 254 once and
    /// itself three times (it repeats below), row 254 weighs row 255 once:
    /// (..=61, 255) person 12, a = 4, 251; (62, 255) person 9, a = 7, 181;
    /// (63, 255) person 3, a = 13, 5; (..=61, 254) person 4, a = 12, 21;
    /// (62, 254) person 3, a = 13, 5; (63, 254) person 1, a = 15, 0; and
    /// row 253 and column 64 no person, 0.
    fn multiclass_edges_bytes() -> Vec<u8> {
        (0..SegmenterKind::Multiclass.len())
            .map(|i| match (i % 256, i / 256) {
                (..=61, 255) => 251,
                (62, 255) => 181,
                (63, 255) | (62, 254) => 5,
                (..=61, 254) => 21,
                (192, _) => 21,
                (193, _) => 251,
                (194.., _) => 255,
                _ => 0,
            })
            .collect()
    }

    /// The matte one [`Taken::step`] stores for a run of `kind` whose fake
    /// segmenter writes `pattern` by index (a multiclass one taken from
    /// the slot).
    fn stepped_matte(kind: SegmenterKind, pattern: fn(usize) -> f32) -> Vec<u8> {
        let store = MatteStore::new().unwrap();
        let script = Shared::default();
        let (mut segmenter, slot) = match kind {
            SegmenterKind::Landscape => {
                let mut shared = super::super::lock(&script);
                (shared.landscape_pattern, shared.alive) = (Some(pattern), 1);
                drop(shared);
                (Some(Fake(Arc::clone(&script), kind)), None)
            }
            SegmenterKind::Multiclass => {
                super::super::lock(&script).multiclass_pattern = Some(pattern);
                (None, Some(ready_slot(&script)))
            }
        };
        let mut buffers = MatteBuffers::new().unwrap();
        let mut make = || -> Result<Fake, StageError> { panic!("not a build") };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            buffers: &mut buffers,
            slot: slot.as_deref(),
            clock: &stepping_clock(0, 0),
            runs: &RunTimes::default(),
        };
        let at = stamp(1, 2);
        let outcome = taken.step(&store, &mut make, (at, kind), store.count());
        assert_eq!(outcome, Outcome::Ran, "{kind:?}");
        let mut out = empty_pair();
        assert_eq!(store.copy_for(at, &mut out), Some(kind_index(kind)));
        out[kind_index(kind)].alpha().to_vec()
    }

    /// Through the step, the stored matte is the smoothstep of the run's
    /// own probabilities closed, eroded and blurred, for both kinds.
    #[test]
    fn a_matte_is_the_smoothstep_of_its_own_runs_blurred_probabilities() {
        assert_eq!(
            stepped_matte(SegmenterKind::Landscape, landscape_edge),
            landscape_edge_bytes()
        );
        assert_eq!(
            stepped_matte(SegmenterKind::Multiclass, multiclass_edges),
            multiclass_edges_bytes()
        );
    }

    /// Through the step, no pass reads past the kind's part: two landscape
    /// runs, one whose buffer holds 1.0 past the part
    /// ([`landscape_edge_ones_past`]) and one 0.25 ([`landscape_edge`]),
    /// both give the hand-worked matte. The part's own texels are 0.25 and
    /// 0.625 down to its last row, so a value read from past it changes
    /// that row. A blur that read a row past would draw 147 and 236 into
    /// the bottom row under 1.0. A closing and erosion that ran over the
    /// rows past would not show under 1.0 (its maximum lifts those rows)
    /// but under 0.25: the minimum would make row 144 0.25 throughout, the
    /// erosion row 143, and the bottom row would read 5 at column 129
    /// ((0.53125 + 3 * 0.25) / 4 = 0.3203125, 4.78) and 21 from 130 on
    /// ((0.625 + 3 * 0.25) / 4 = 0.34375), where the part alone gives 251
    /// and 255.
    /// The part holds 0.25 and 0.625, not 0 and 1, so that such mixed
    /// values fall between the bounds (0.30, 0.55) and make bytes of their
    /// own rather than 0 or 255.
    #[test]
    fn no_pass_reads_past_the_kinds_part() {
        let matte = stepped_matte(SegmenterKind::Landscape, landscape_edge_ones_past);
        assert_eq!(matte, landscape_edge_bytes());
        assert_eq!(
            matte,
            stepped_matte(SegmenterKind::Landscape, landscape_edge)
        );
    }

    /// The switch frame's matte is the multiclass run's own: the stored
    /// matte equals the hand-written matte of the run's probabilities
    /// closed, eroded and blurred, and the take's `forget()` clears the
    /// landscape working matte held before it.
    #[test]
    fn the_switch_frame_matte_is_the_multiclass_runs_own() {
        let store = MatteStore::new().unwrap();
        let script = Shared::default();
        super::super::lock(&script).multiclass_pattern = Some(multiclass_edges);
        super::super::lock(&script).alive = 1;
        let mut segmenter = Some(Fake(Arc::clone(&script), SegmenterKind::Landscape));
        let mut buffers = MatteBuffers::new().unwrap();
        buffers.work[0] = matte_of_kind(SegmenterKind::Landscape, 1, 7);
        buffers.probabilities.fill(0.5);
        let slot = ready_slot(&script);
        let mut make = || -> Result<Fake, StageError> { panic!("not a build") };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            buffers: &mut buffers,
            slot: Some(&slot),
            clock: &stepping_clock(0, 0),
            runs: &RunTimes::default(),
        };
        let at = stamp_at(1, 2, 10_000_000);
        let outcome = taken.step(
            &store,
            &mut make,
            (at, SegmenterKind::Multiclass),
            store.count(),
        );
        assert_eq!(outcome, Outcome::Ran);
        let mut out = empty_pair();
        assert_eq!(store.copy_for(at, &mut out), Some(1));
        assert_eq!(out[1].alpha(), multiclass_edges_bytes());
        assert!(
            buffers.work[0].stamp().is_none(),
            "the landscape working matte cleared at the take"
        );
    }

    /// The first run of the taken segmenter panics: a counted `Panic`, not
    /// a `Build` (the take is not a build).
    #[test]
    fn the_first_multiclass_run_panicking_is_a_panic_not_a_build() {
        let link = link();
        let script = Shared::default();
        super::super::lock(&script).multiclass_run_panics = true;
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(slot));
        assert!(step(&link, stamp(1, 1)).0.built.is_some(), "premise");
        let failed = step_kind(&link, stamp(1, 2), SegmenterKind::Multiclass).0;
        assert_eq!(
            failed.failure,
            Some(Failure {
                kind: FailureKind::Panic,
                stamp: stamp(1, 2),
                segmenter: SegmenterKind::Multiclass,
            })
        );
        stop(&link, thread);
    }

    /// "Drop everything" with the effect off also empties the slot.
    #[test]
    fn drop_everything_empties_the_slot() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        link.mailbox.section(|desk| {
            slot.flags.set_wanted(false);
            desk.drop_all();
        });
        assert!(
            step(&link, stamp(1, 1)).0.built.is_some(),
            "the drop was handled"
        );
        assert!(!slot.flags.waits() && slot.take().is_none());
        stop(&link, thread);
    }

    /// "Drop everything" with the effect off empties the slot before it
    /// drops the segmenter it holds, so that, with the effect off, no
    /// segmenter alive means the slot was emptied.
    #[test]
    fn drop_everything_empties_the_slot_before_the_held_segmenter_drops() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        assert!(
            step(&link, stamp(1, 1)).0.built.is_some(),
            "premise: a segmenter held"
        );
        // A run, so that the drop has probabilities and a matte to zero.
        assert_eq!(step(&link, stamp(1, 2)).0.successes, [1, 0]);
        {
            let mut shared = super::super::lock(&script);
            assert_eq!(shared.alive, 2, "premise: the held one and the slot's");
            shared.flags = Some(Arc::clone(&slot.flags));
        }
        link.mailbox.section(|desk| {
            slot.flags.set_wanted(false);
            desk.drop_all();
        });
        assert!(
            step(&link, stamp(1, 3)).0.built.is_some(),
            "the drop was handled"
        );
        assert_eq!(
            super::super::lock(&script).waits_at_drop,
            [false, false],
            "the slot emptied before either drop"
        );
        let buffers = stop(&link, thread);
        assert!(all(&buffers.probabilities, 0.0), "probabilities");
        for matte in &buffers.work {
            assert_eq!(matte.stamp(), None, "working matte");
            assert!(matte.alpha().iter().all(|&a| a == 0));
        }
    }

    /// The thread holding a landscape segmenter it built, and an empty slot
    /// of a loop with the effect on.
    fn holding_with_empty_slot(
        link: &Arc<MatteLink>,
        script: &Shared,
    ) -> (
        Arc<PreparedSlot<Fake>>,
        std::thread::JoinHandle<MatteBuffers>,
    ) {
        let slot = Arc::new(PreparedSlot::new(wanted_flags()));
        let thread = start_with_slot(link, script, false, Some(Arc::clone(&slot)));
        assert!(
            step(link, stamp(1, 1)).0.built.is_some(),
            "premise: a segmenter held"
        );
        (slot, thread)
    }

    /// The product's order with the request still pending: the off writes
    /// `wanted` and asks for the drop, the next on writes `wanted` again
    /// and a preparation is put, all before the matte thread takes the
    /// request (the section holds the mailbox, so it cannot take it
    /// sooner). The drop keeps that preparation and drops the thread's own
    /// segmenter.
    #[test]
    fn a_switch_offs_late_drop_keeps_a_preparation_made_for_the_effect_on_again() {
        let link = link();
        let script = Shared::default();
        let (slot, thread) = holding_with_empty_slot(&link, &script);
        link.mailbox.section(|desk| {
            slot.flags.set_wanted(false);
            desk.switch_off();
            slot.flags.set_wanted(true);
            super::super::lock(&script).alive += 1;
            slot.put(Fake(Arc::clone(&script), SegmenterKind::Multiclass));
        });
        assert!(
            step(&link, stamp(1, 2)).0.built.is_some(),
            "the drop was handled: the held segmenter went and one was built"
        );
        {
            let shared = super::super::lock(&script);
            assert_eq!(shared.built, 2, "the thread's own segmenter was dropped");
            assert_eq!(shared.alive, 2, "the new build and the kept preparation");
        }
        assert!(slot.flags.waits(), "the preparation was kept");
        assert!(slot.take().is_some());
        stop(&link, thread);
    }

    /// The mirror of the late drop: the request is made while the effect
    /// is wanted, and the off is written before the thread takes it. What
    /// counts is `wanted` when the drop is taken, so the slot is emptied.
    #[test]
    fn a_switch_offs_drop_with_the_effect_still_off_empties_the_slot() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        link.mailbox.section(|desk| {
            desk.switch_off();
            slot.flags.set_wanted(false);
        });
        assert!(
            step(&link, stamp(1, 1)).0.built.is_some(),
            "the drop was handled"
        );
        assert!(!slot.flags.waits() && slot.take().is_none());
        assert_eq!(super::super::lock(&script).alive, 1, "only the build");
        stop(&link, thread);
    }

    /// A fall-back's drop: the choice no longer allows the multiclass
    /// model, so the slot is emptied though the effect is wanted.
    #[test]
    fn a_fall_backs_drop_empties_the_slot_though_the_effect_is_wanted() {
        let link = link();
        let script = Shared::default();
        let choice = Arc::new(SegmenterChoice::new(SegmenterKind::Multiclass));
        let flags = Arc::new(Flags::new(Arc::new(Preparing::new()), Arc::clone(&choice)));
        flags.set_wanted(true);
        let slot = Arc::new(PreparedSlot::new(flags));
        super::super::lock(&script).alive += 1;
        slot.put(Fake(Arc::clone(&script), SegmenterKind::Multiclass));
        assert!(slot.flags.waits(), "premise: ready");
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        link.mailbox.section(|desk| {
            choice.fall_back();
            desk.switch_off();
        });
        assert!(
            step(&link, stamp(1, 1)).0.built.is_some(),
            "the drop was handled"
        );
        assert!(!slot.flags.waits() && slot.take().is_none());
        assert_eq!(super::super::lock(&script).alive, 1, "only the build");
        stop(&link, thread);
    }

    /// A close by rule while the effect is on and the multiclass model
    /// allowed keeps what waits: an accepted cost (the model stays loaded
    /// while the stage is closed and the effect on, until the next
    /// switch-off or the loop's end) that a fix of that limit will change.
    #[test]
    fn a_close_by_rules_drop_keeps_the_slot_while_the_effect_is_wanted_and_multiclass_allowed() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        link.mailbox.section(|desk| desk.drop_all());
        assert!(
            step(&link, stamp(1, 1)).0.built.is_some(),
            "the drop was handled"
        );
        assert!(slot.flags.waits(), "kept");
        assert!(slot.take().is_some());
        stop(&link, thread);
    }

    /// A preparation kept by a late drop is freed by the next switch-off
    /// taken with the effect off: no model stays loaded under 그대로.
    #[test]
    fn a_kept_preparation_is_freed_by_the_next_switch_off() {
        let link = link();
        let script = Shared::default();
        let (slot, thread) = holding_with_empty_slot(&link, &script);
        link.mailbox.section(|desk| {
            slot.flags.set_wanted(false);
            desk.switch_off();
            slot.flags.set_wanted(true);
            super::super::lock(&script).alive += 1;
            slot.put(Fake(Arc::clone(&script), SegmenterKind::Multiclass));
        });
        assert!(
            step(&link, stamp(1, 2)).0.built.is_some(),
            "premise: handled"
        );
        assert!(slot.flags.waits(), "premise: kept");
        link.mailbox.section(|desk| {
            slot.flags.set_wanted(false);
            desk.switch_off();
        });
        assert!(
            step(&link, stamp(1, 3)).0.built.is_some(),
            "the second drop was handled"
        );
        assert!(!slot.flags.waits() && slot.take().is_none());
        assert_eq!(
            super::super::lock(&script).alive,
            1,
            "only the newest build: the kept session was freed"
        );
        stop(&link, thread);
    }

    /// A preparation that handed over a segmenter of another kind than the
    /// multiclass input's: it is dropped and the step is "not ready"; what
    /// is held is untouched, and nothing panics.
    #[test]
    fn a_prepared_segmenter_of_the_wrong_kind_is_refused() {
        let store = MatteStore::new().unwrap();
        let script = Shared::default();
        super::super::lock(&script).alive = 2;
        let mut segmenter = Some(Fake(Arc::clone(&script), SegmenterKind::Landscape));
        let mut buffers = MatteBuffers::new().unwrap();
        let slot = PreparedSlot::new(wanted_flags());
        slot.put(Fake(Arc::clone(&script), SegmenterKind::Landscape));
        let mut make = || -> Result<Fake, StageError> { panic!("not a build") };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            buffers: &mut buffers,
            slot: Some(&slot),
            clock: &stepping_clock(0, 0),
            runs: &RunTimes::default(),
        };
        let at = stamp_at(1, 2, 10_000_000);
        let outcome = taken.step(
            &store,
            &mut make,
            (at, SegmenterKind::Multiclass),
            store.count(),
        );
        assert_eq!(outcome, Outcome::NotReady);
        assert_eq!(
            super::super::lock(&script).alive,
            1,
            "the wrong one dropped"
        );
        assert!(segmenter.is_some(), "what is held kept");
        assert_eq!(slot.take().map(|_| ()), None);
    }

    /// Drops: records whether the loop already read the matte thread as
    /// done when it is dropped.
    struct SeesHalt(Arc<MatteLink>, Arc<std::sync::atomic::AtomicBool>);

    impl Drop for SeesHalt {
        fn drop(&mut self) {
            let done = super::super::lock(&self.0.halt).matte_done;
            self.1.store(done, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// The matte thread's end closes the slot BEFORE the loop is told the
    /// thread is done: the segmenter waiting in the slot is dropped by the
    /// close while `matte_done` is still false.
    #[test]
    fn the_slot_is_closed_before_the_thread_is_read_as_done() {
        let link = self::link();
        let slot = PreparedSlot::new(wanted_flags());
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(true));
        slot.put(SeesHalt(Arc::clone(&link), Arc::clone(&seen)));
        drop(MatteDone(&link, Some(&slot)));
        assert!(
            !seen.load(std::sync::atomic::Ordering::SeqCst),
            "the close came first"
        );
        assert!(super::super::lock(&link.halt).matte_done);
    }

    /// The thread's end closes the slot, also when the thread panics: a
    /// put after it is refused.
    #[test]
    fn the_thread_ending_closes_the_slot_also_by_a_panic() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        // With a worker, `closed` is what makes `may_ask` false below.
        slot.flags.set_worker(std::thread::current());
        let thread = start_with_slot(&link, &script, false, Some(Arc::clone(&slot)));
        stop(&link, thread);
        assert!(!slot.flags.may_ask());
        super::super::lock(&script).alive += 1;
        slot.put(Fake(Arc::clone(&script), SegmenterKind::Multiclass));
        assert!(slot.take().is_none(), "refused after the end");
        let (link, slot) = (self::link(), ready_slot(&script));
        slot.flags.set_worker(std::thread::current());
        let shared = (Arc::clone(&link), Arc::clone(&slot));
        let panicked = std::thread::spawn(move || {
            let _done = MatteDone(&shared.0, Some(&shared.1));
            panic!("the matte thread panics");
        })
        .join();
        assert!(panicked.is_err(), "premise");
        assert!(slot.take().is_none() && !slot.flags.may_ask());
        assert!(super::super::lock(&link.halt).matte_done);
    }

    /// A failure names the kind of the input its step was taken for.
    #[test]
    fn a_failure_names_the_segmenter_kind_of_its_step() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        let mut own = input_of(1.0);
        assert!(post_kind(
            &mailbox,
            &mut own,
            stamp(1, 1),
            SegmenterKind::Multiclass
        ));
        assert!(
            mailbox
                .try_next(&mut input_of(0.0), &store, false)
                .is_some()
        );
        mailbox.finish(Outcome::Failed(FailureKind::Fatal));
        let report = mailbox.section(|desk| desk.take_report());
        assert_eq!(
            report.failure,
            Some(Failure {
                kind: FailureKind::Fatal,
                stamp: stamp(1, 1),
                segmenter: SegmenterKind::Multiclass,
            })
        );
    }

    /// A held multiclass segmenter (taken at a switch) meeting a landscape
    /// input is dropped and a landscape one built for that input, which is
    /// not run; the next landscape input runs and stores a matte of its size.
    #[test]
    fn a_held_multiclass_segmenter_meeting_a_landscape_input_is_dropped_and_landscape_built() {
        let link = link();
        let script = Shared::default();
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(slot));
        assert!(step(&link, stamp(1, 1)).0.built.is_some(), "premise");
        let switched = step_kind(&link, stamp(1, 2), SegmenterKind::Multiclass).0;
        assert_eq!(switched.successes, [0, 1], "premise: multiclass held");
        let rebuilt = step_kind(&link, stamp(1, 3), SegmenterKind::Landscape).0;
        assert_eq!(rebuilt.built, Some(stamp(1, 3)), "{rebuilt:?}");
        {
            let script = super::super::lock(&script);
            assert_eq!((script.built, script.alive), (2, 1));
        }
        let ran = step_kind(&link, stamp(1, 4), SegmenterKind::Landscape).0;
        assert_eq!(ran.successes, [1, 0]);
        let mut out = empty_pair();
        assert_eq!(link.store.copy_for(stamp(1, 4), &mut out), Some(0));
        stop(&link, thread);
    }

    /// The build that follows a drop for another kind is a build: its panic
    /// is a `Build` failure of the posted kind, not a `Panic`.
    #[test]
    fn a_panic_in_the_build_after_a_mismatch_drop_is_a_build_failure() {
        let link = link();
        let script = Shared::default();
        super::super::lock(&script).panics_at_build = Some(2);
        let slot = ready_slot(&script);
        let thread = start_with_slot(&link, &script, false, Some(slot));
        assert!(step(&link, stamp(1, 0)).0.built.is_some(), "premise");
        let switched = step_kind(&link, stamp(1, 1), SegmenterKind::Multiclass).0;
        assert_eq!(switched.successes, [0, 1], "premise: multiclass held");
        let failed = step_kind(&link, stamp(1, 2), SegmenterKind::Landscape).0;
        assert_eq!(
            failed.failure,
            Some(Failure {
                kind: FailureKind::Build,
                stamp: stamp(1, 2),
                segmenter: SegmenterKind::Landscape,
            })
        );
        assert_eq!(super::super::lock(&script).alive, 0, "the old one dropped");
        stop(&link, thread);
    }

    /// A segmenter of another kind than its input is dropped, and the step
    /// itself zeroes the probabilities and both working mattes, whatever
    /// its callers do around it.
    #[test]
    fn a_mismatch_drop_zeroes_the_probabilities_and_the_working_mattes() {
        let store = MatteStore::new().unwrap();
        let script = Shared::default();
        super::super::lock(&script).alive = 1;
        let mut segmenter = Some(Fake(Arc::clone(&script), SegmenterKind::Multiclass));
        let mut buffers = MatteBuffers::new().unwrap();
        buffers.probabilities.fill(0.5);
        buffers.work[1] = matte_of_kind(SegmenterKind::Multiclass, 1, 7);
        let mut make = || {
            super::super::lock(&script).alive += 1;
            Ok(Fake(Arc::clone(&script), SegmenterKind::Landscape))
        };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            buffers: &mut buffers,
            slot: None,
            clock: &stepping_clock(0, 0),
            runs: &RunTimes::default(),
        };
        let input = (stamp(1, 2), SegmenterKind::Landscape);
        let outcome = taken.step(&store, &mut make, input, store.count());
        assert_eq!(outcome, Outcome::Built);
        assert!(all(&buffers.probabilities, 0.0));
        assert!(buffers.work.iter().all(|matte| matte.stamp().is_none()));
        assert_eq!(
            segmenter.as_ref().map(Segment::kind),
            Some(SegmenterKind::Landscape)
        );
    }

    // --- Run times ---

    /// A capture clock for a test: it reads `start` ms first and moves by
    /// `step` ms (which may be negative) after each reading.
    fn stepping_clock(start: u64, step: i64) -> super::super::Clock {
        let now = Arc::new(std::sync::atomic::AtomicU64::new(start));
        Arc::new(move || {
            let read = now.load(std::sync::atomic::Ordering::SeqCst);
            let next = read.saturating_add_signed(step);
            now.store(next, std::sync::atomic::Ordering::SeqCst);
            CaptureTime::from_duration(Duration::from_millis(read))
        })
    }

    /// One real [`Taken::step`] of a segmenter of `kind` (a multiclass one
    /// taken from the slot) under `clock`, the fake's run doing what
    /// `script` says: the outcome and the run times noted.
    fn timed_step(
        kind: SegmenterKind,
        clock: &super::super::Clock,
        script: &Shared,
    ) -> (Outcome, [[u64; 6]; 2]) {
        let store = MatteStore::new().unwrap();
        let runs = RunTimes::default();
        let (mut segmenter, slot) = match kind {
            SegmenterKind::Landscape => {
                super::super::lock(script).alive = 1;
                (Some(Fake(Arc::clone(script), kind)), None)
            }
            SegmenterKind::Multiclass => (None, Some(ready_slot(script))),
        };
        let mut buffers = MatteBuffers::new().unwrap();
        let mut make = || -> Result<Fake, StageError> { panic!("not a build") };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            buffers: &mut buffers,
            slot: slot.as_deref(),
            clock,
            runs: &runs,
        };
        let outcome = taken.step(&store, &mut make, (stamp(1, 2), kind), store.count());
        (outcome, runs.snapshot())
    }

    /// One count in `kind`'s cell `bucket`, none elsewhere.
    fn one_run(kind: SegmenterKind, bucket: usize) -> [[u64; 6]; 2] {
        let mut runs = [[0; 6]; 2];
        runs[kind_index(kind)][bucket] = 1;
        runs
    }

    /// Through the real step and the clock it is handed: a run of 19 ms is
    /// under 20, one of 20 is not; one of 89 under 90, one of 90 in the
    /// last cell; each in its kind's row.
    #[test]
    fn each_run_is_counted_in_its_time_bucket() {
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            for (millis, bucket) in [(19, 0), (20, 1), (89, 4), (90, 5)] {
                let clock = stepping_clock(1000, millis);
                let (outcome, runs) = timed_step(kind, &clock, &Shared::default());
                assert_eq!(outcome, Outcome::Ran, "{kind:?} {millis}");
                assert_eq!(runs, one_run(kind, bucket), "{kind:?} {millis}");
            }
        }
    }

    /// `note`'s cells: under 20, 33, 50, 66 and 90 ms, and 90 ms or more.
    #[test]
    fn a_run_is_noted_in_its_time_bucket_by_kind() {
        let cases = [
            (0, 0),
            (19, 0),
            (20, 1),
            (32, 1),
            (33, 2),
            (49, 2),
            (50, 3),
            (65, 3),
            (66, 4),
            (89, 4),
            (90, 5),
            (10_000, 5),
        ];
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            for (millis, bucket) in cases {
                let runs = RunTimes::default();
                runs.note(kind, Duration::from_millis(millis));
                assert_eq!(runs.snapshot(), one_run(kind, bucket), "{kind:?} {millis}");
            }
        }
    }

    /// A run whose clock reads earlier after it than before it has no
    /// duration: it is not noted, not even as zero.
    #[test]
    fn a_run_whose_clock_went_back_is_not_noted() {
        let clock = stepping_clock(1000, -10);
        let (outcome, runs) = timed_step(SegmenterKind::Landscape, &clock, &Shared::default());
        assert_eq!(outcome, Outcome::Ran, "premise");
        assert_eq!(runs, [[0; 6]; 2]);
    }

    /// A run that fails is noted by its time; one that panics is not.
    #[test]
    fn a_failed_run_is_noted_and_a_panicked_one_is_not() {
        let script = Shared::default();
        super::super::lock(&script).runs.push_back(Err(RETRY));
        let clock = stepping_clock(1000, 40);
        let (outcome, runs) = timed_step(SegmenterKind::Landscape, &clock, &script);
        assert_eq!(outcome, Outcome::Failed(FailureKind::Retry), "premise");
        assert_eq!(runs, one_run(SegmenterKind::Landscape, 2));

        let script = Shared::default();
        super::super::lock(&script).multiclass_run_panics = true;
        let (outcome, runs) = timed_step(SegmenterKind::Multiclass, &clock, &script);
        assert_eq!(outcome, Outcome::Failed(FailureKind::Panic), "premise");
        assert_eq!(runs, [[0; 6]; 2]);
    }

    /// On the matte thread: a build, three runs that answer, one that
    /// fails and a multiclass input with no prepared segmenter ("not
    /// ready"). The run times hold the three answers and the failure, all
    /// of the landscape kind, and nothing for the build or the not-ready
    /// step.
    #[test]
    fn every_completed_run_is_noted_once() {
        let link = link();
        let script = Shared::default();
        super::super::lock(&script).runs.extend([
            Ok(Some(1.0)),
            Ok(Some(1.0)),
            Err(RETRY),
            Ok(Some(1.0)),
        ]);
        let thread = start(&link, &script, false);
        assert!(step(&link, stamp(1, 1)).0.built.is_some(), "premise: built");
        let mut successes = [0, 0];
        for sequence in 2..=5 {
            let report = step(&link, stamp(1, sequence)).0;
            successes[0] += report.successes[0];
            successes[1] += report.successes[1];
        }
        let report = step_kind(&link, stamp(1, 6), SegmenterKind::Multiclass).0;
        assert!(report.not_ready && report.successes == [0, 0], "premise");
        stop(&link, thread);
        assert_eq!(successes, [3, 0], "premise");
        let runs = link.runs.snapshot();
        let noted = runs.map(|kind| kind.iter().sum::<u64>());
        assert_eq!(noted, [u64::from(successes[0]) + 1, 0], "{runs:?}");
    }
}
