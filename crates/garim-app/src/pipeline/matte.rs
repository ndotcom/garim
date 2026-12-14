// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's matte thread and what it shares (ADR-0028): the
//! mailbox between the inference thread and the matte thread, the store of
//! the last four mattes the output thread composes with, and the temporal
//! smoothing of the model's probabilities.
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
//! The matte thread reaches only a [`MatteLink`]: the mailbox, the store
//! and the loop's halt flags, never the loop's shared state, so a thread
//! left inside a hung build or run keeps no camera frame, plan or status of
//! a stopped loop alive. Its own input box is zeroed after every step,
//! outside the lock, so it holds no picture while it waits; its smoothing
//! state, probabilities and working matte are zeroed on a drop, on a new
//! capture generation and after every failure.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LockResult, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

use garim_core::{FrameStamp, Matte, Recovery, StageError};
use garim_vision::{SEGMENT_MAX_INPUT_LEN, SEGMENT_MAX_LEN, SegmenterKind};

use super::{Halt, Segment};
use crate::platform::{self, LoopThread};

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
fn kind_index(kind: SegmenterKind) -> usize {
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
    /// Runs that answered (saturating).
    pub(super) successes: u32,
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
/// build's error or panic is `Build`; a panic in the run, the smoothing or
/// the store's `put` is `Panic`.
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
    /// Drop the segmenter and zero the smoothing state.
    DropAll,
    /// A new capture generation: zero the smoothing state, keep the
    /// segmenter.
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

    /// Asks the matte thread to drop its segmenter and smoothing state.
    pub(super) fn drop_all(&mut self) {
        self.mail.drop_all = true;
        self.notify = true;
    }

    /// Asks the matte thread to zero its smoothing state and keep its
    /// segmenter (a new capture generation).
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
            (Outcome::Ran, Some(_)) => report.successes = report.successes.saturating_add(1),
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
    mail.in_flight = Some(InFlight {
        stamp,
        switches: mail.switches,
        kind,
        build: !holds,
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
    /// generation, at most `MATTE_AGE_BOUND` frames older, never a later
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

/// The weight kept from the previous state per period (ADR-0028, item 7):
/// 0.25 for the new probabilities at 30 frames a second, as Jitsi's.
const KEPT_PER_PERIOD: f64 = 0.75;
/// Periods per second of capture time: `T` is a thirtieth of a second.
const PERIODS_PER_SECOND: f64 = 30.0;
/// The smoothstep's bounds (ADR-0028, item 7; Jitsi's): at or below the
/// lower a model pixel is background, at or above the upper the person.
const SMOOTHSTEP_LOW: f32 = 0.10;
const SMOOTHSTEP_HIGH: f32 = 0.50;

/// The smoothstep's bounds for `kind`'s weights. The multiclass kind's are
/// to be fixed by measurement over the clips before a slice that runs it
/// merges (the design's §6); until then they are the landscape kind's.
pub(super) fn smoothstep_bounds(kind: SegmenterKind) -> (f32, f32) {
    match kind {
        SegmenterKind::Landscape | SegmenterKind::Multiclass => (SMOOTHSTEP_LOW, SMOOTHSTEP_HIGH),
    }
}

/// What one input does to the smoothing state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Smoothing {
    /// s = p: no previous input, another generation, or a gap that is
    /// negative or not finite.
    Reset,
    /// dt == 0: the state unchanged and no matte made.
    Unchanged,
    /// s = (1 - w) p + w s_prev, w = 0.75^(dt / T), T = 1/30 s.
    Blend(f32),
}

/// The step for `input` after the input `previous` was smoothed in, by the
/// capture time between them (ADR-0028, item 7): the weight decays with
/// time, not with runs, so a starved thread keeps no old outline. The other
/// resets (a fault, a drop, a new generation) are the caller's, by passing
/// `None`.
pub(super) fn smoothing(previous: Option<FrameStamp>, input: FrameStamp) -> Smoothing {
    let Some(previous) = previous else {
        return Smoothing::Reset;
    };
    if previous.generation() != input.generation() {
        return Smoothing::Reset;
    }
    let Some(gap) = input.time().checked_duration_since(previous.time()) else {
        return Smoothing::Reset;
    };
    if gap.is_zero() {
        return Smoothing::Unchanged;
    }
    let kept = KEPT_PER_PERIOD.powf(gap.as_secs_f64() * PERIODS_PER_SECOND);
    if kept.is_finite() {
        Smoothing::Blend(kept as f32)
    } else {
        Smoothing::Reset
    }
}

/// Applies `step` to `state` from `probabilities`, value by value; false
/// for `Unchanged` (no matte this input). The caller hands slices of one
/// kind's length: a debug build asserts it; a release build walks unequal
/// slices to the shorter, never a panic.
pub(super) fn smooth(step: Smoothing, probabilities: &[f32], state: &mut [f32]) -> bool {
    debug_assert_eq!(probabilities.len(), state.len());
    let pairs = state.iter_mut().zip(probabilities);
    match step {
        Smoothing::Unchanged => return false,
        Smoothing::Reset => pairs.for_each(|(s, &p)| *s = p),
        Smoothing::Blend(kept) => pairs.for_each(|(s, &p)| *s = (1.0 - kept) * p + kept * *s),
    }
    true
}

/// `smoothstep(low, high)` of each state value, times 255 and rounded, into
/// `alpha`: exactly 0 at or below `low`, 255 at or above `high`; NaN gives
/// 0. `(low, high)` is [`smoothstep_bounds`] of the kind. The caller hands
/// slices of one kind's length: a debug build asserts it; a release build
/// walks unequal slices to the shorter, never a panic.
pub(super) fn matte_alpha(state: &[f32], alpha: &mut [u8], (low, high): (f32, f32)) {
    debug_assert_eq!(state.len(), alpha.len());
    for (a, &s) in alpha.iter_mut().zip(state) {
        *a = if s.is_nan() || s <= low {
            0
        } else if s >= high {
            255
        } else {
            let t = (s - low) / (high - low);
            (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8
        };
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
}

impl MatteLink {
    /// The mailbox and the store, beside the loop's halt flags. `None` only
    /// when a matte of the model's size cannot be made.
    pub(super) fn new(halt: Arc<Mutex<Halt>>, halt_changed: Arc<Condvar>) -> Option<MatteLink> {
        Some(MatteLink {
            mailbox: Mailbox::new(),
            store: MatteStore::new()?,
            halt,
            halt_changed,
        })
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
    /// kind's leading part.
    probabilities: Box<[f32]>,
    /// `SEGMENT_MAX_LEN` values; the smoothing state in the kind's leading
    /// part.
    state: Box<[f32]>,
    /// The mattes written from the state, one of each kind's size, then
    /// stored.
    work: [Matte; 2],
}

impl MatteBuffers {
    /// Zeroed buffers of the largest kind's sizes and a working matte of
    /// each. `None` only when a matte cannot be made.
    pub(super) fn new() -> Option<MatteBuffers> {
        Some(MatteBuffers {
            own: vec![0.0; SEGMENT_MAX_INPUT_LEN].into_boxed_slice(),
            probabilities: vec![0.0; SEGMENT_MAX_LEN].into_boxed_slice(),
            state: vec![0.0; SEGMENT_MAX_LEN].into_boxed_slice(),
            work: mattes()?,
        })
    }

    /// Zeroes the whole smoothing state and probabilities and both working
    /// mattes.
    fn forget(&mut self) {
        self.state.fill(0.0);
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

/// Marks the matte thread ended when it drops, however the thread ends: the
/// mailbox says so (the inference thread then closes the stage) and the
/// stop's wait is woken.
struct MatteDone<'a>(&'a MatteLink);

impl Drop for MatteDone<'_> {
    fn drop(&mut self) {
        self.0.mailbox.end();
        super::lock(&self.0.halt).matte_done = true;
        self.0.halt_changed.notify_all();
    }
}

/// Starts the matte thread, `garim-matte`, on `link` alone. It builds its
/// segmenter with `make` only when it is handed an input while it holds
/// none, and runs until the mailbox says stop.
///
/// # Errors
///
/// The loop's start error when the thread cannot be spawned.
pub(super) fn spawn_matte<S: Segment + 'static>(
    link: Arc<MatteLink>,
    make: impl FnMut() -> Result<S, StageError> + Send + 'static,
    buffers: MatteBuffers,
) -> Result<JoinHandle<()>, StageError> {
    super::spawn("garim-matte", move || {
        let _done = MatteDone(&link);
        // The inference thread's class: the matte is made beside detection,
        // for the output thread to compose the same frame with.
        let raised = platform::raise_loop_thread(LoopThread::Inference);
        tracing::debug!(?raised, "matte thread raised");
        drop(run(&link, make, buffers));
    })
}

/// The matte thread's loop: takes what [`Mailbox::next`] hands it until
/// `Stop`, and returns its buffers then (the thread drops them).
fn run<S: Segment>(
    link: &MatteLink,
    mut make: impl FnMut() -> Result<S, StageError>,
    mut buffers: MatteBuffers,
) -> MatteBuffers {
    let mut segmenter: Option<S> = None;
    let mut previous: Option<FrameStamp> = None;
    loop {
        match link
            .mailbox
            .next(&mut buffers.own, &link.store, segmenter.is_some())
        {
            Next::Stop => return buffers,
            Next::DropAll => {
                segmenter = None;
                buffers.forget();
                previous = None;
            }
            // A new capture generation: the segmenter is the same model.
            Next::Forget => {
                buffers.forget();
                previous = None;
            }
            Next::Input {
                stamp,
                kind,
                store_count,
            } => {
                let mut taken = Taken {
                    segmenter: &mut segmenter,
                    previous: &mut previous,
                    buffers: &mut buffers,
                };
                let outcome = taken.step(&link.store, &mut make, (stamp, kind), store_count);
                buffers.own.fill(0.0);
                if let Outcome::Failed(kind) = outcome {
                    previous = None;
                    buffers.forget();
                    if kind != FailureKind::Retry {
                        segmenter = None;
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
    previous: &'a mut Option<FrameStamp>,
    buffers: &'a mut MatteBuffers,
}

impl<S: Segment> Taken<'_, S> {
    /// Builds the segmenter (the input is not run) or runs it on the own
    /// box, smooths and stores the matte. A segmenter of another kind than
    /// the input's is dropped first, and the step goes on as with none: it
    /// builds, so a mismatch costs one build and never strands the stage.
    /// The whole step is under one catch: a panic in the build is `Build`,
    /// one in the run, the smoothing or the store's `put` is `Panic`.
    fn step(
        &mut self,
        store: &MatteStore,
        make: &mut impl FnMut() -> Result<S, StageError>,
        (stamp, kind): (FrameStamp, SegmenterKind),
        store_count: u64,
    ) -> Outcome {
        if self
            .segmenter
            .as_ref()
            .is_some_and(|held| held.kind() != kind)
        {
            // The choice only moves to the landscape model, so a mismatch
            // is always a held multiclass segmenter meeting a landscape
            // input; a landscape build has the hold bound whether or not
            // `InFlight::build` was set. A change that lets the choice move
            // back must revisit `decide`.
            debug_assert_eq!(kind, SegmenterKind::Landscape);
            *self.segmenter = None;
            *self.previous = None;
            self.buffers.forget();
        }
        // After the drop: a panic in the build that follows is `Build`.
        let building = self.segmenter.is_none();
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
                match segmenter.segment(&buffers.own, &mut buffers.probabilities) {
                    Ok(()) => {
                        let (previous, kind) = (*self.previous, segmenter.kind());
                        *self.previous =
                            smooth_and_store(buffers, store, previous, stamp, kind, store_count);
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
}

/// After a run of a segmenter of `kind`: smooths the kind's part of the
/// probabilities into the kind's part of the state and, unless the gap was
/// zero, writes the kind's matte and stores it (a `put` the store refuses
/// is still a run that answered). Returns the new `previous`.
fn smooth_and_store(
    buffers: &mut MatteBuffers,
    store: &MatteStore,
    previous: Option<FrameStamp>,
    stamp: FrameStamp,
    kind: SegmenterKind,
    store_count: u64,
) -> Option<FrameStamp> {
    after_run_seam();
    let step = smoothing(previous, stamp);
    let length = kind.len();
    let state = &mut buffers.state[..length];
    if smooth(step, &buffers.probabilities[..length], state) {
        let work = &mut buffers.work[kind_index(kind)];
        matte_alpha(state, work.alpha_mut(), smoothstep_bounds(kind));
        work.commit(stamp);
        store.put(work, store_count);
    }
    if step == Smoothing::Unchanged {
        previous
    } else {
        Some(stamp)
    }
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
        assert_eq!(buffers.state.len(), SEGMENT_MAX_LEN);
        assert_eq!(buffers.own.len(), SEGMENT_MAX_INPUT_LEN);
        buffers.probabilities.fill(0.5);
        buffers.state.fill(0.5);
        buffers.work = [
            matte_of_kind(SegmenterKind::Landscape, 1, 7),
            matte_of_kind(SegmenterKind::Multiclass, 1, 7),
        ];
        buffers.forget();
        assert!(all(&buffers.probabilities, 0.0) && all(&buffers.state, 0.0));
        for matte in &buffers.work {
            assert_eq!(matte.stamp(), None);
            assert!(matte.alpha().iter().all(|&a| a == 0));
        }
    }

    /// Both kinds use Jitsi's bounds until the multiclass kind's are
    /// measured (the design's §6).
    #[test]
    fn the_smoothstep_bounds_are_the_landscape_ones_for_both_kinds() {
        for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
            assert_eq!(smoothstep_bounds(kind), (0.10, 0.50), "{kind:?}");
        }
    }

    #[test]
    fn smoothed_matte_older_than_bound_is_absent() {
        let store = MatteStore::new().unwrap();
        assert!(store.put(&matte_of(1, 5, 9), store.count()));
        assert_eq!(given_for(&store, stamp(1, 6)), Some((5, 9)));
        assert_eq!(given_for(&store, stamp(1, 7)), None);
    }

    // --- The smoothing ---

    /// A thirtieth of a second, to the nanosecond.
    const PERIOD_NANOS: u64 = 33_333_333;

    fn weight(previous_nanos: u64, input_nanos: u64) -> Smoothing {
        smoothing(
            Some(stamp_at(1, 1, previous_nanos)),
            stamp_at(1, 2, input_nanos),
        )
    }

    fn blend_weight(step: Smoothing) -> f32 {
        match step {
            Smoothing::Blend(w) => w,
            other => panic!("not a blend: {other:?}"),
        }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    #[test]
    fn the_smoothing_weight_decays_with_the_gap() {
        let start = 1_000_000_000;
        let one = blend_weight(weight(start, start + PERIOD_NANOS));
        assert!(close(one, 0.75), "{one}");
        let two = blend_weight(weight(start, start + 2 * PERIOD_NANOS));
        assert!(close(two, 0.5625), "{two}");
        let thirty = blend_weight(weight(start, start + 1_000_000_000));
        assert!(close(thirty, 0.75_f32.powi(30)), "{thirty}");
        assert!((1.7e-4..1.9e-4).contains(&thirty), "{thirty}");
        assert_eq!(weight(start, start), Smoothing::Unchanged);
        // 15 frames a second: one frame is two periods.
        let fifteen = blend_weight(weight(start, start + 66_666_667));
        assert!(close(fifteen, 0.5625), "{fifteen}");
        // A gap split in two composes to the weight of the whole gap.
        let (a, b) = (12_345_678, 45_678_901);
        let whole = blend_weight(weight(start, start + a + b));
        let parts = blend_weight(weight(start, start + a)) * blend_weight(weight(start, start + b));
        assert!(close(whole, parts), "{whole} {parts}");
    }

    #[test]
    fn the_smoothing_resets_on_a_negative_gap_and_another_generation() {
        assert_eq!(weight(2_000_000_000, 1_000_000_000), Smoothing::Reset);
        let other = smoothing(Some(stamp(1, 1)), stamp(2, 2));
        assert_eq!(other, Smoothing::Reset);
        assert_eq!(smoothing(None, stamp(1, 2)), Smoothing::Reset);
    }

    /// A second without a run leaves nothing of the old outline: the
    /// weight is by time, not by run.
    #[test]
    fn a_starved_matte_thread_does_not_show_an_old_outline() {
        let mut state = [1.0_f32; 8];
        let probabilities = [0.0_f32; 8];
        let step = weight(1_000_000_000, 2_000_000_000);
        assert!(smooth(step, &probabilities, &mut state));
        let mut alpha = [7_u8; 8];
        matte_alpha(
            &state,
            &mut alpha,
            smoothstep_bounds(SegmenterKind::Landscape),
        );
        assert_eq!(alpha, [0; 8]);
    }

    #[test]
    fn smooth_resets_blends_and_leaves_alone() {
        let mut state = [0.2_f32, 0.8];
        assert!(smooth(Smoothing::Reset, &[0.6, 0.4], &mut state));
        assert_eq!(state, [0.6, 0.4]);
        assert!(smooth(Smoothing::Blend(0.75), &[1.0, 0.0], &mut state));
        assert!(close(state[0], 0.25 + 0.75 * 0.6) && close(state[1], 0.75 * 0.4));
        let before = state;
        assert!(!smooth(Smoothing::Unchanged, &[1.0, 1.0], &mut state));
        assert_eq!(state, before);
    }

    #[test]
    fn the_smoothstep_is_exact_at_its_bounds() {
        let state = [
            f32::NEG_INFINITY,
            -1.0,
            0.0,
            0.10,
            0.50,
            0.75,
            1.0,
            f32::INFINITY,
            f32::NAN,
            0.20,
            0.40,
        ];
        let mut alpha = [9_u8; 11];
        matte_alpha(
            &state,
            &mut alpha,
            smoothstep_bounds(SegmenterKind::Landscape),
        );
        assert_eq!(alpha[..9], [0, 0, 0, 0, 255, 255, 255, 255, 0]);
        // Off the rounding edge (39.84 and 215.16), by the formula itself.
        let exact = |x: f32| {
            let t = (x - 0.10) / 0.40;
            (t * t * (3.0 - 2.0 * t) * 255.0).round() as u8
        };
        assert_eq!(alpha[9..], [exact(0.20), exact(0.40)]);
        assert_eq!(alpha[9..], [40, 215]);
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
    }

    type Shared = Arc<Mutex<Script>>;

    struct Fake(Shared, SegmenterKind);

    impl Drop for Fake {
        fn drop(&mut self) {
            super::super::lock(&self.0).alive -= 1;
        }
    }

    impl Segment for Fake {
        fn segment(&mut self, _: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
            let mut script = super::super::lock(&self.0);
            script.zero_on_entry.push(all(probabilities, 0.0));
            if let Some(p) = script.runs.pop_front().unwrap_or(Ok(Some(1.0)))? {
                probabilities.fill(p);
            }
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
    /// `panic_after_run`.
    fn start(
        link: &Arc<MatteLink>,
        script: &Shared,
        panic_after_run: bool,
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
            let _done = MatteDone(&link);
            run(&link, make, MatteBuffers::new().unwrap())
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

    /// The seam's panic after a run that answered is caught as `Panic`, a
    /// counted failure, and the segmenter is dropped.
    #[test]
    fn a_panic_in_the_smoothing_is_a_counted_failure() {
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
        assert_eq!(report.successes, 0);
        assert_eq!(super::super::lock(&script).alive, 0, "dropped");
        let buffers = stop(&link, thread);
        assert!(all(&buffers.own, 0.0), "no picture kept after the panic");
        assert!(all(&buffers.state, 0.0) && all(&buffers.probabilities, 0.0));
        assert!(buffers.work.iter().all(|matte| matte.stamp().is_none()));
    }

    #[test]
    fn drop_all_zeroes_the_state_the_probabilities_and_the_working_matte() {
        let link = link();
        let script = Shared::default();
        let thread = start(&link, &script, false);
        step(&link, stamp(1, 1));
        assert_eq!(step(&link, stamp(1, 2)).0.successes, 1);
        assert!(
            link.store
                .copy_for(stamp(1, 2), &mut empty_pair())
                .is_some(),
            "premise"
        );
        link.mailbox.section(|desk| desk.drop_all());
        // The next input is built, not run: the drop came first and the
        // build writes none of the three.
        assert_eq!(step(&link, stamp(1, 3)).0.built, Some(stamp(1, 3)));
        assert_eq!(super::super::lock(&script).built, 2);
        assert_eq!(super::super::lock(&script).alive, 1);
        let buffers = stop(&link, thread);
        assert!(all(&buffers.state, 0.0), "state");
        assert!(all(&buffers.probabilities, 0.0), "probabilities");
        for matte in &buffers.work {
            assert_eq!(matte.stamp(), None, "working matte");
            assert!(matte.alpha().iter().all(|&a| a == 0));
        }
    }

    /// A forget zeroes the probabilities (the next run finds them zero) and
    /// the smoothing's past (the next run resets instead of blending in
    /// the old outline), and keeps the segmenter (no build).
    #[test]
    fn forget_zeroes_the_state_the_probabilities_and_the_working_matte_and_keeps_the_segmenter() {
        let link = link();
        let script = Shared::default();
        // The third run writes no probabilities: what it smooths is what the
        // forget left.
        super::super::lock(&script)
            .runs
            .extend([Ok(Some(1.0)), Ok(None)]);
        let thread = start(&link, &script, false);
        step(&link, stamp(1, 1));
        assert_eq!(step(&link, stamp(1, 2)).0.successes, 1);
        link.mailbox.section(|desk| desk.forget());
        assert_eq!(step(&link, stamp(1, 3)).0.successes, 1, "run, not built");
        {
            let script = super::super::lock(&script);
            assert_eq!((script.built, script.alive), (1, 1), "the segmenter kept");
            assert_eq!(script.zero_on_entry, [true, true], "probabilities zeroed");
        }
        let buffers = stop(&link, thread);
        assert_eq!(buffers.work[0].stamp(), Some(stamp(1, 3)));
        assert!(
            buffers.work[0].alpha().iter().all(|&a| a == 0),
            "no blend with the outline from before the forget"
        );
        assert!(all(&buffers.state, 0.0));
    }

    // --- Two kinds ---

    /// A take records the posted kind, and whether the matte thread will
    /// build for it (it holds no segmenter).
    #[test]
    fn the_take_records_the_posted_kind_and_whether_it_builds() {
        let mailbox = Mailbox::new();
        let store = MatteStore::new().unwrap();
        let mut own = input_of(0.0);
        for (sequence, kind, holds) in [
            (1, SegmenterKind::Multiclass, false),
            (2, SegmenterKind::Landscape, true),
        ] {
            let mut input = input_of(1.0);
            assert!(post_kind(&mailbox, &mut input, stamp(1, sequence), kind));
            let next = mailbox.try_next(&mut own, &store, holds);
            assert!(
                matches!(next, Some(Next::Input { kind: taken, .. }) if taken == kind),
                "{next:?}"
            );
            let in_flight = mailbox.section(|desk| desk.in_flight()).unwrap();
            assert_eq!((in_flight.kind, in_flight.build), (kind, !holds));
            mailbox.finish(Outcome::Ran);
        }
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

    /// A segmenter of another kind than the input is dropped and a new one
    /// built for that input, which is not run; the next input of that kind
    /// runs and stores a matte of its size.
    #[test]
    fn a_segmenter_of_another_kind_is_dropped_and_rebuilt_not_skipped() {
        let link = link();
        let script = Shared::default();
        super::super::lock(&script)
            .kinds
            .extend([SegmenterKind::Multiclass, SegmenterKind::Landscape]);
        let thread = start(&link, &script, false);
        let multiclass = step_kind(&link, stamp(1, 1), SegmenterKind::Multiclass).0;
        assert_eq!(multiclass.built, Some(stamp(1, 1)));
        let rebuilt = step_kind(&link, stamp(1, 2), SegmenterKind::Landscape).0;
        assert_eq!(rebuilt.built, Some(stamp(1, 2)), "{rebuilt:?}");
        {
            let script = super::super::lock(&script);
            assert_eq!((script.built, script.alive), (2, 1));
            assert!(script.zero_on_entry.is_empty(), "nothing was run");
        }
        let ran = step_kind(&link, stamp(1, 3), SegmenterKind::Landscape).0;
        assert_eq!(ran.successes, 1);
        let mut out = empty_pair();
        assert_eq!(link.store.copy_for(stamp(1, 3), &mut out), Some(0));
        stop(&link, thread);
    }

    /// The build that follows a drop for another kind is a build: its panic
    /// is a `Build` failure of the posted kind, not a `Panic`.
    #[test]
    fn a_panic_in_the_build_after_a_mismatch_drop_is_a_build_failure() {
        let link = link();
        let script = Shared::default();
        {
            let mut script = super::super::lock(&script);
            script.kinds.push_back(SegmenterKind::Multiclass);
            script.panics_at_build = Some(2);
        }
        let thread = start(&link, &script, false);
        let built = step_kind(&link, stamp(1, 1), SegmenterKind::Multiclass).0;
        assert_eq!(built.built, Some(stamp(1, 1)));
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

    /// A segmenter of another kind than its input is dropped with the
    /// smoothing's past: the step itself forgets the previous stamp and
    /// zeroes the state, the probabilities and both working mattes, whatever
    /// its callers do around it.
    #[test]
    fn a_mismatch_drop_forgets_the_previous_stamp_and_the_state() {
        let store = MatteStore::new().unwrap();
        let script = Shared::default();
        super::super::lock(&script).alive = 1;
        let mut segmenter = Some(Fake(Arc::clone(&script), SegmenterKind::Multiclass));
        let mut previous = Some(stamp(1, 1));
        let mut buffers = MatteBuffers::new().unwrap();
        buffers.state.fill(0.5);
        buffers.probabilities.fill(0.5);
        buffers.work[1] = matte_of_kind(SegmenterKind::Multiclass, 1, 7);
        let mut make = || {
            super::super::lock(&script).alive += 1;
            Ok(Fake(Arc::clone(&script), SegmenterKind::Landscape))
        };
        let mut taken = Taken {
            segmenter: &mut segmenter,
            previous: &mut previous,
            buffers: &mut buffers,
        };
        let input = (stamp(1, 2), SegmenterKind::Landscape);
        let outcome = taken.step(&store, &mut make, input, store.count());
        assert_eq!(outcome, Outcome::Built);
        assert_eq!(previous, None);
        assert!(all(&buffers.state, 0.0) && all(&buffers.probabilities, 0.0));
        assert!(buffers.work.iter().all(|matte| matte.stamp().is_none()));
        assert_eq!(
            segmenter.as_ref().map(Segment::kind),
            Some(SegmenterKind::Landscape)
        );
    }
}
