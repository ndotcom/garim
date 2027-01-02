// SPDX-License-Identifier: GPL-3.0-or-later
//! The host's reader thread, `garim-capture-ring` (ADR-0032): it takes the child's records and frames, hands frames on
//! through the camera's publisher, runs the listing check the policy asks
//! for and every reopen, and is the only thread that starts children after
//! `open`. So once it has finished no child of its camera can be started
//! any more, which is what the ending waits for.
//!
//! Everything of one child is one [`Live`] value, replaced as a whole at a
//! start and dropped as a whole when the child is given up, so nothing of
//! an old child (a late end of its channel) is ever seen after.
//!
//! Each reopen step looks at `closing` under the lock first and stops,
//! starting nothing, once it is set. No lock is held across a wait, a
//! start, a listing, a `put` or a terminate; a start's question takes the
//! camera's lock for the length of one read.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use super::child::LOG_DROPPED;
use super::gate::{Gate, Reservation, StartedGuard, Watch};
use super::host::{Asking, Shared, TURN};
use super::policy::{Answer, LookUp, NoDevice};
use super::records::{ChildState, Decoded, Decoder, Record, device_chunks};
use super::ring::{CopyOutcome, Peek, Reader, init};
use super::seams::{Backend, Clock, Put, Receiver, Region, Sender, Started, Wake, Waker, Woke};
use crate::capture::{Capture, DeviceId, END_FINAL_BOUND};
use crate::handoff::{Fill, Published, Publisher};

/// The most records taken per turn; when that many were taken the next
/// turn takes more without waiting, so leftovers never sit behind an
/// edge-triggered wake.
const RECORDS_PER_TURN: usize = 32;
/// Log lines a child may have written per second.
const LINES_PER_SECOND: u32 = 20;

fn capture_error(kind: CaptureErrorKind) -> StageError {
    StageError::capture(kind)
}

/// The last frame the host kept of one child.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cursor {
    pub(crate) n: u64,
    pub(crate) time: CaptureTime,
}

/// Everything that belongs to one child.
pub(crate) struct Live<B: Backend> {
    pub(crate) child: Arc<Watch>,
    pub(crate) receiver: B::Receiver,
    pub(crate) wake: B::Wake,
    pub(crate) decoder: Decoder,
    pub(crate) region: Arc<B::Region>,
    /// The child's number in its camera (1 for the first).
    pub(crate) index: u64,
    pub(crate) cursor: Cursor,
}

/// A start that did not make a child that was asked to open.
pub(crate) struct NotBegun;

/// A started child, recorded in the gate: its `Live`, its sender, its
/// waker, the guard that ends it until its owner records it, and the
/// start's value its `Open` must carry.
pub(crate) struct Begun<B: Backend> {
    pub(crate) live: Live<B>,
    pub(crate) sender: B::Sender,
    pub(crate) waker: Arc<dyn Waker>,
    pub(crate) guard: StartedGuard,
    pub(crate) value: u64,
}

/// Starts one child: the gate knows the process
/// before anything else can go wrong, and from `start`'s return a guard
/// ends it on any early way out or panic. Nothing is sent to it yet: its
/// owner records it first, so a child started while the camera closes is
/// never asked to open. Its `Live` has index 0; the caller numbers it.
/// `still` is handed to the backend's start, which asks it where it waits.
pub(crate) fn begin_child<B: Backend>(
    backend: &B,
    clock: &Clock,
    reservation: Reservation,
    id: u64,
    size: FrameSize,
    still: &dyn Fn() -> bool,
) -> Result<Begun<B>, NotBegun> {
    let value = start_value(clock);
    let started = backend
        .start(size, &|words| init(words, size, value), still)
        .map_err(|_| NotBegun)?;
    let Started {
        region,
        sender,
        receiver,
        wake,
        child,
    } = started;
    let watch = Watch::new(child);
    let guard = StartedGuard::new(&watch);
    reservation.fill(id, Arc::clone(&watch));
    let waker = wake.waker();
    let live = Live {
        child: watch,
        receiver,
        wake,
        decoder: Decoder::default(),
        region,
        index: 0,
        cursor: Cursor {
            n: 0,
            time: CaptureTime::from_duration(Duration::ZERO),
        },
    };
    Ok(Begun {
        live,
        sender,
        waker,
        guard,
        value,
    })
}

/// This start's value, which the child checks in its ring's header so
/// that it writes only into the region of its own start: a counter of this process mixed with the
/// clock and the process id; it says the region belongs to this start and
/// is not a secret.
fn start_value(clock: &Clock) -> u64 {
    static STARTS: AtomicU64 = AtomicU64::new(1);
    let count = STARTS.fetch_add(1, Ordering::Relaxed);
    let nanos = u64::try_from(clock().as_duration().as_nanos()).unwrap_or(u64::MAX);
    count.rotate_left(40) ^ nanos ^ (u64::from(std::process::id()) << 20)
}

/// Sends `Start`, the id's chunks and `Open`; false when any did not go
/// (a full channel at open is `ProcessNotStarted`, as a refused start is).
pub(crate) fn ask_to_open<S: Sender>(
    sender: &mut S,
    value: u64,
    device: &DeviceId,
    (size, fps): Asking,
) -> bool {
    let Some(chunks) = device_chunks(device) else {
        return false;
    };
    let mut put = |record: Record| sender.put(&record.encode()) == Put::Done;
    put(Record::Start { value })
        && chunks.into_iter().all(&mut put)
        && put(Record::Open { size, fps })
}

/// How the wait for a child's answer to `Open` ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Awaited {
    Opened,
    Failed(CaptureErrorKind),
    Ended,
    Malformed,
    TimedOut,
    Closing,
}

/// Waits for `Opened`, `Failed` or the child's end until `bound` on
/// `clock`, looking at `closing` after every return of the wait; other
/// records go to `other`.
pub(crate) fn await_opened<B: Backend>(
    live: &mut Live<B>,
    clock: &Clock,
    bound: Duration,
    size: FrameSize,
    closing: &dyn Fn() -> bool,
    other: &mut dyn FnMut(Record),
) -> Awaited {
    let deadline = clock().as_duration().saturating_add(bound);
    let mut peer_gone = false;
    loop {
        if let Some(awaited) = answer_of(live, size, other) {
            return awaited;
        }
        if peer_gone {
            return Awaited::Ended;
        }
        if closing() {
            return Awaited::Closing;
        }
        let left = deadline.saturating_sub(clock().as_duration());
        if left.is_zero() {
            return Awaited::TimedOut;
        }
        peer_gone = live.wake.wait(left.min(TURN)) == Woke::PeerGone;
    }
}

/// The records there now, until an answer or none is left.
fn answer_of<B: Backend>(
    live: &mut Live<B>,
    size: FrameSize,
    other: &mut dyn FnMut(Record),
) -> Option<Awaited> {
    loop {
        let receiver = &mut live.receiver;
        match live.decoder.next(|into| receiver.take(into).ok()) {
            Decoded::Record(Record::Opened { size: opened }) if opened == size => {
                return Some(Awaited::Opened);
            }
            Decoded::Record(Record::Failed { kind }) => return Some(Awaited::Failed(kind)),
            Decoded::Record(
                record @ (Record::State { .. } | Record::Log { .. } | Record::FramePublished),
            ) => other(record),
            Decoded::Record(_) | Decoded::Malformed => return Some(Awaited::Malformed),
            Decoded::PeerEnded => return Some(Awaited::Ended),
            Decoded::Nothing => return None,
        }
    }
}

/// How one look at the ring ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Taken {
    /// Nothing new, a torn slot (retried at the next wake), or a frame
    /// dropped for want of a free slot.
    Nothing,
    /// A frame was handed to the consumers.
    Handed,
    /// The child wrote what a correct child never writes.
    Malformed,
}

/// The per-frame step: says the host has looked, judges the newest
/// publication and copies it into a pool slot, starting a new generation
/// when the child or its epoch changed. Allocates nothing.
pub(crate) fn take_frame(
    reader: &Reader<'_>,
    publisher: &mut Publisher,
    cursor: &mut Cursor,
    key: &mut Option<(u64, u64)>,
    child_index: u64,
    now: &dyn Fn() -> CaptureTime,
) -> Taken {
    reader.clear_wake_pending();
    let (n, time, epoch) = match reader.peek(cursor.n, cursor.time, now) {
        Peek::Nothing | Peek::Torn => return Taken::Nothing,
        Peek::Malformed => return Taken::Malformed,
        Peek::Ready { n, time, epoch } => (n, time, epoch),
    };
    if *key != Some((child_index, epoch)) {
        publisher.new_generation();
        *key = Some((child_index, epoch));
    }
    let published = publisher.publish_with(time, |mut out| match reader.copy(n, &mut out) {
        CopyOutcome::Copied => Fill::Keep,
        CopyOutcome::Torn => Fill::Abandon,
    });
    match published {
        Published::Handed => {
            *cursor = Cursor { n, time };
            Taken::Handed
        }
        // The frame is gone either way; the next wake looks at the newest.
        Published::Dropped => {
            *cursor = Cursor { n, time };
            Taken::Nothing
        }
        Published::Abandoned => Taken::Nothing,
    }
}

/// One bucket for all of a child's `Log` records: at most
/// [`LINES_PER_SECOND`] lines a second of capture time; the lines dropped
/// are logged once, as a count, before the next allowed line. Fixed size.
#[derive(Default)]
pub(crate) struct Limiter {
    window: Option<CaptureTime>,
    lines: u32,
    dropped: u64,
}

impl Limiter {
    /// Whether a line may be logged at `now`, and how many were dropped
    /// before it (to be told first).
    fn allow(&mut self, now: CaptureTime) -> Option<u64> {
        let fresh = self.window.is_none_or(|start| {
            now.checked_duration_since(start)
                .is_some_and(|since| since >= Duration::from_secs(1))
        });
        if fresh {
            self.window = Some(now);
            self.lines = 0;
        }
        if self.lines >= LINES_PER_SECOND {
            self.dropped = self.dropped.saturating_add(1);
            return None;
        }
        self.lines += 1;
        Some(std::mem::take(&mut self.dropped))
    }

    /// Logs the child's line `code` with its numbers, in fixed words: the
    /// neutral half's below 0x0100, the backend's above.
    pub(crate) fn log<B: Backend>(
        &mut self,
        backend: &B,
        code: u16,
        numbers: [u64; 3],
        now: CaptureTime,
    ) {
        let Some(dropped) = self.allow(now) else {
            return;
        };
        if dropped > 0 {
            tracing::warn!(
                dropped,
                "the capture process logged too fast; lines dropped"
            );
        }
        let line = logged(backend, code, numbers);
        match line.numbers {
            // The fixed words go as a field: no message is formatted.
            Some([a, b, c]) => {
                let words = line.words;
                tracing::warn!(code, a, b, c, words, "the capture process logged a line");
            }
            None => tracing::warn!(code, "the capture process sent an unknown log code"),
        }
    }

    /// Lines dropped and not yet told (the tests' view).
    #[cfg(test)]
    pub(crate) fn dropped(&self) -> u64 {
        self.dropped
    }
}

/// What one of a child's log lines becomes in the host's log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Logged {
    /// The fixed words of its code.
    pub(crate) words: &'static str,
    /// Its numbers: only for a code someone knows, so that a faulty child
    /// cannot put bytes of its choosing into the host's log.
    pub(crate) numbers: Option<[u64; 3]>,
}

/// The neutral half's words below 0x0100, the backend's from there; an
/// unknown code is logged as the code alone.
pub(crate) fn logged<B: Backend>(backend: &B, code: u16, numbers: [u64; 3]) -> Logged {
    let known = match code {
        LOG_DROPPED => Some("the capture process's channel was full; log lines dropped"),
        0x0100.. => backend.log_line(code),
        _ => None,
    };
    match known {
        Some(words) => Logged {
            words,
            numbers: Some(numbers),
        },
        None => Logged {
            words: "the capture process sent an unknown log code",
            numbers: None,
        },
    }
}

/// The reader thread's own state.
pub(crate) struct ReaderThread<B: Backend, L> {
    shared: Arc<Shared<B>>,
    gate: Arc<Gate>,
    id: u64,
    backend: Arc<B>,
    listing: Arc<L>,
    clock: Clock,
    ready_bound: Duration,
    asking: Asking,
    publisher: Publisher,
    live: Option<Live<B>>,
    limiter: Limiter,
    /// The generation key of the last frame handed on: (child, epoch).
    key: Option<(u64, u64)>,
    /// The old children a reopen answered `OldChildNotEnded` for.
    not_ended: Vec<Arc<Watch>>,
    /// Take records and look at the ring before the next wait: the last
    /// turn took the most records, or an open's wait may have taken a frame
    /// signal (the child signals again only once the host has looked).
    more: bool,
}

impl<B: Backend, L: Capture + Send + Sync + 'static> ReaderThread<B, L> {
    #[expect(
        clippy::too_many_arguments,
        reason = "one constructor, called once by `open`, with what the thread owns"
    )]
    pub(crate) fn new(
        shared: Arc<Shared<B>>,
        gate: Arc<Gate>,
        id: u64,
        backend: Arc<B>,
        listing: Arc<L>,
        clock: Clock,
        ready_bound: Duration,
        asking: Asking,
        publisher: Publisher,
        live: Live<B>,
        limiter: Limiter,
    ) -> ReaderThread<B, L> {
        ReaderThread {
            shared,
            gate,
            id,
            backend,
            listing,
            clock,
            ready_bound,
            asking,
            publisher,
            live: Some(live),
            limiter,
            key: None,
            not_ended: Vec::new(),
            // The open's wait may have taken a frame signal, or left
            // records behind `Opened`: look before the first wait.
            more: true,
        }
    }

    /// Starts the thread.
    pub(crate) fn spawn(self) -> std::io::Result<JoinHandle<()>> {
        thread::Builder::new()
            .name(String::from("garim-capture-ring"))
            .spawn(move || self.run())
    }

    fn run(mut self) {
        while self.turn() {}
        self.close();
    }

    /// One turn of the loop; false once the camera closes.
    pub(crate) fn turn(&mut self) -> bool {
        let do_reopen = {
            let mut state = self.shared.lock();
            if state.closing {
                return false;
            }
            state.asked = false;
            state.policy.wants_reopen()
        };
        self.reap();
        self.listing_check();
        if do_reopen {
            self.reopen();
        } else if std::mem::take(&mut self.more) {
            self.drain();
        } else {
            self.wait();
        }
        true
    }

    /// CLOSE: the child is dropped, NOT terminated (its sender, taken by
    /// the end, was the ask; terminating at the bounds is the ending's).
    fn close(&mut self) {
        self.live = None;
        self.shared.lock().waker = None;
        #[cfg(test)]
        {
            let (finished, changed) = &self.shared.finished;
            *finished
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = true;
            changed.notify_all();
        }
    }

    fn closing(&self) -> bool {
        self.shared.lock().closing
    }

    fn now(&self) -> CaptureTime {
        (self.clock)()
    }

    /// Step 2: forgets the children seen exited (but the live one), and
    /// tells the policy when the old children a reopen gave up on are all
    /// gone.
    fn reap(&mut self) {
        let live = self.live.as_ref().map(|live| Arc::clone(&live.child));
        self.shared.lock().watches.retain(|watch| {
            !watch.has_exited() || live.as_ref().is_some_and(|live| Arc::ptr_eq(live, watch))
        });
        if !self.not_ended.is_empty() && self.not_ended.iter().all(|watch| watch.has_exited()) {
            self.not_ended.clear();
            let now = self.now();
            self.shared.lock().policy.withdrawn(now);
        }
    }

    /// Step 2b: the policy's listing check, with no lock held across the
    /// listing. Starts nothing.
    fn listing_check(&mut self) {
        let now = self.now();
        if !self.shared.lock().policy.wants_listing_check(now) {
            return;
        }
        let listed = self.listing.devices();
        let now = self.now();
        self.shared.lock().policy.listing_checked(&listed, now);
    }

    /// Step 4's wait: on the live child's wake, else on the condvar.
    fn wait(&mut self) {
        let Some(live) = self.live.as_mut() else {
            self.idle_wait();
            return;
        };
        match live.wake.wait(TURN) {
            Woke::Record | Woke::Frame => self.drain(),
            Woke::PeerGone => {
                self.drain();
                if self.live.is_some() && !self.more {
                    self.lose(CaptureErrorKind::Other);
                }
            }
            Woke::Asked | Woke::TimedOut => {}
        }
    }

    /// The wait with no child: bounded by [`TURN`] while a child of this
    /// camera has not exited or the device is not known gone (so a
    /// withdrawn hold and the policy's listing checks are seen), unbounded
    /// otherwise.
    fn idle_wait(&self) {
        let state = self.shared.lock();
        if state.asked || state.closing {
            return;
        }
        let bounded =
            state.watches.iter().any(|watch| !watch.has_exited()) || !state.policy.known_gone();
        #[cfg(test)]
        self.shared.idle_waits.fetch_add(1, Ordering::SeqCst);
        if bounded {
            drop(self.shared.turn.wait_timeout(state, TURN));
        } else {
            drop(self.shared.turn.wait(state));
        }
    }

    /// Takes at most [`RECORDS_PER_TURN`] records, then the newest frame.
    fn drain(&mut self) {
        let mut taken = 0;
        while taken < RECORDS_PER_TURN {
            let Some(live) = self.live.as_mut() else {
                return;
            };
            let receiver = &mut live.receiver;
            match live.decoder.next(|into| receiver.take(into).ok()) {
                Decoded::Record(record) => {
                    taken += 1;
                    if !self.handle(record) {
                        return;
                    }
                }
                Decoded::Nothing => break,
                Decoded::PeerEnded | Decoded::Malformed => {
                    self.lose(CaptureErrorKind::Other);
                    return;
                }
            }
        }
        self.more = taken == RECORDS_PER_TURN;
        self.take();
    }

    /// One record of a live child; false when the child was given up.
    fn handle(&mut self, record: Record) -> bool {
        let now = self.now();
        match record {
            Record::State {
                what: what @ ChildState::InterruptedBegan,
            } => return self.interrupted(what, now),
            Record::State { what } => {
                // An `Act` is seen by the next turn's `wants_reopen`.
                self.shared.lock().policy.state(what, now);
            }
            Record::Log { code, numbers } => self.limiter.log(&*self.backend, code, numbers, now),
            // A frame arrives as this record where the wake is the
            // channel (macOS), as `Woke::Frame` elsewhere: the same look
            // at the ring follows either way.
            Record::FramePublished => {}
            Record::Failed { kind } => {
                self.lose(kind);
                return false;
            }
            _ => {
                self.lose(CaptureErrorKind::Other);
                return false;
            }
        }
        true
    }

    /// The child's camera was interrupted while streaming: as in process
    /// (`macos/session.rs`), every receiver gets `Busy` at once and the
    /// next frame starts a new generation, so nothing made before the
    /// interruption is carried onto frames after it. It is no loss (the
    /// child lives and owes no reopen), so the policy is told `state`, not
    /// `lost`. A frame already in the ring is handed on first, in the old
    /// generation, so the count the policy sees includes it (unless every
    /// slot is held: then it is dropped and not counted); a frame torn
    /// now or written after the record goes out after `Busy`, in the new
    /// generation: the same race as in process, where the notification and
    /// the capture callback share one publisher. The policy is told before
    /// the error is out, as for a loss (`publish_loss`). False when the
    /// look at the ring lost the child: that loss stands alone.
    fn interrupted(&mut self, what: ChildState, now: CaptureTime) -> bool {
        self.take();
        if self.live.is_none() {
            return false;
        }
        self.shared.lock().policy.state(what, now);
        self.publisher.fail(capture_error(CaptureErrorKind::Busy));
        true
    }

    /// The newest frame, if any; a malformed slot, or a region no ring of
    /// the host's size fits, fails the stream.
    fn take(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let taken = match Reader::new(live.region.words(), self.asking.0) {
            Some(reader) => take_frame(
                &reader,
                &mut self.publisher,
                &mut live.cursor,
                &mut self.key,
                live.index,
                &*self.clock,
            ),
            None => Taken::Malformed,
        };
        self.shared
            .pool_drops
            .store(self.publisher.dropped_frames(), Ordering::Relaxed);
        if taken == Taken::Malformed {
            self.lose(CaptureErrorKind::Other);
        }
    }

    /// The stream fails with `kind`, the policy is told, and the child is
    /// given up. Nothing restarts by itself.
    ///
    /// While the camera closes it is none of that: the end's ask (its
    /// sender's drop, made after `closing` was set under the lock) ends the
    /// child's channel, so an end seen in a turn that began before the
    /// close is the end that was asked. The child is let go as `close`
    /// lets it go, not terminated (the ending terminates at its bounds),
    /// and nothing is published or told to the policy; the callers see
    /// `live` gone, as after a loss, and the next turn closes. This covers
    /// a child that has opened: inside a reopen's wait the give-up paths
    /// of `answer_next` and `failed_next` still terminate, on purpose (a
    /// child that never opened is ended, not asked).
    fn lose(&mut self, kind: CaptureErrorKind) {
        if self.closing() {
            self.live = None;
            return;
        }
        self.publish_loss(kind);
        self.give_up();
    }

    /// Tells the policy of the loss, then publishes it: a receiver that
    /// takes the error and waits again must find the stored kind in the
    /// timeout hook, where the system stores one, never a plain timeout.
    /// `acted` and `answered` go the other way (after their error is out)
    /// because a policy may read the publisher's counts there as the
    /// baseline that error belongs to, as the Windows backend's `advance`
    /// (`windows/callback.rs`) reads `counts.now()` right after its act's
    /// `fail(Timeout)`.
    fn publish_loss(&mut self, kind: CaptureErrorKind) {
        let now = self.now();
        self.shared.lock().policy.lost(kind, now);
        self.publisher.fail(capture_error(kind));
    }

    /// Terminates the live child and forgets it; its watch stays in
    /// `watches` until it is seen exited.
    fn give_up(&mut self) {
        if let Some(live) = self.live.take() {
            live.child.terminate();
        }
        let sender = {
            let mut state = self.shared.lock();
            state.waker = None;
            state.region = None;
            state.sender.take()
        };
        drop(sender);
    }

    /// A reopen, in steps: a, the act; b and c, the old children; d, the
    /// look-up; e and f, the next child's start and record; g, its answer.
    fn reopen(&mut self) {
        if !self.act() || !self.end_old_children() {
            return;
        }
        let Some(device) = self.look_up() else {
            return;
        };
        let Some(reservation) = self.reserve() else {
            return;
        };
        if self.start_next(reservation, &device) {
            self.await_next(&device);
        }
    }

    /// Step a: the neutral frame, and the policy's stored loss cleared.
    fn act(&mut self) -> bool {
        if self.closing() {
            return false;
        }
        // Published before `acted`, unlike a loss: a policy may take the
        // counts at `acted`, with this error in them, as its baseline (the
        // Windows backend's `advance` in `windows/callback.rs` does).
        self.publisher
            .fail(capture_error(CaptureErrorKind::Timeout));
        let now = self.now();
        let mut state = self.shared.lock();
        if state.closing {
            return false;
        }
        state.policy.acted(now);
        true
    }

    /// Steps b and c: gives up the live child and waits for every child
    /// of this camera to exit, up to [`END_FINAL_BOUND`]; false when the
    /// camera closes or one outlives the bound (answered then).
    fn end_old_children(&mut self) -> bool {
        if self.closing() {
            return false;
        }
        self.give_up();
        let deadline = self.now().as_duration().saturating_add(END_FINAL_BOUND);
        loop {
            let unexited = self.shared.unexited();
            let Some(first) = unexited.first() else {
                return true;
            };
            if self.closing() {
                return false;
            }
            let left = deadline.saturating_sub(self.now().as_duration());
            if left.is_zero() {
                let now = self.now();
                self.shared
                    .lock()
                    .policy
                    .answered(Answer::OldChildNotEnded, now);
                self.not_ended = unexited;
                return false;
            }
            first.wait(left.min(TURN));
        }
    }

    /// Step d: the look-up, with the listing made outside the lock.
    fn look_up(&mut self) -> Option<DeviceId> {
        let rule = {
            let mut state = self.shared.lock();
            if state.closing {
                return None;
            }
            state.policy.device_rule()
        };
        let listed = match self.listing.devices() {
            Ok(listed) => listed,
            Err(error) => {
                self.publisher.fail(error);
                self.answer(Answer::ListingFailed);
                return None;
            }
        };
        let default = if rule.look_up == LookUp::TheDeviceOrDefault && !rule.listed_in(&listed) {
            match self.listing.default_device() {
                Ok(default) => default,
                Err(error) => {
                    self.publisher.fail(error);
                    self.answer(Answer::ListingFailed);
                    return None;
                }
            }
        } else {
            None
        };
        match rule.choose(&listed, default.as_ref()) {
            Ok(device) if device_chunks(&device).is_some() => Some(device),
            Ok(_) | Err(NoDevice) => {
                self.publish_loss(CaptureErrorKind::NotFound);
                self.answer(Answer::NoDevice);
                None
            }
        }
    }

    fn answer(&self, answer: Answer) {
        let now = self.now();
        self.shared.lock().policy.answered(answer, now);
    }

    /// Step e's reservation (the plain one: step b waited already).
    fn reserve(&self) -> Option<Reservation> {
        if self.closing() {
            return None;
        }
        match self.gate.reserve() {
            Ok(reservation) => Some(reservation),
            Err(_) => {
                self.answer(Answer::StartFailed);
                None
            }
        }
    }

    /// Steps e and f: starts the next child and records it; only then is
    /// it asked to open, and only then does the camera hold its sender. A
    /// closing seen at either look lets the guard end it.
    fn start_next(&mut self, reservation: Reservation, device: &DeviceId) -> bool {
        let size = self.asking.0;
        // An end or a quit during the start is felt through this question
        // (ADR-0032; issue #1135); a no is a failed start, which the
        // closing camera's policy ignores.
        let shared = &self.shared;
        let still = || !shared.lock().closing;
        let begun = begin_child(
            &*self.backend,
            &self.clock,
            reservation,
            self.id,
            size,
            &still,
        );
        let Ok(begun) = begun else {
            self.answer(Answer::StartFailed);
            return false;
        };
        let Begun {
            mut live,
            mut sender,
            waker,
            guard,
            value,
        } = begun;
        {
            let mut state = self.shared.lock();
            state.watches.push(Arc::clone(&live.child));
            if state.closing {
                drop(state);
                drop(guard);
                return false;
            }
            state.child_index += 1;
            live.index = state.child_index;
            state.waker = Some(waker);
            state.region = Some(Arc::clone(&live.region));
        }
        let asked = ask_to_open(&mut sender, value, device, self.asking);
        let mut state = self.shared.lock();
        if state.closing || !asked {
            state.waker = None;
            state.region = None;
            drop(state);
            drop(sender);
            drop(guard);
            if !asked {
                self.answer(Answer::StartFailed);
            }
            return false;
        }
        state.sender = Some(sender);
        drop(state);
        guard.disarm();
        self.live = Some(live);
        true
    }

    /// Step g: the new child's answer.
    fn await_next(&mut self, device: &DeviceId) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let (shared, limiter, backend, clock) =
            (&self.shared, &mut self.limiter, &*self.backend, &self.clock);
        let closing = || shared.lock().closing;
        let mut other = |record: Record| match record {
            // Nothing is published, an interruption's `Busy` included: the
            // new child streams nothing yet, and its first frame starts a
            // new generation anyway.
            Record::State { what } => {
                let now = clock();
                shared.lock().policy.state(what, now);
            }
            Record::Log { code, numbers } => limiter.log(backend, code, numbers, clock()),
            _ => {}
        };
        let awaited = await_opened(
            live,
            clock,
            self.ready_bound,
            self.asking.0,
            &closing,
            &mut other,
        );
        self.answer_next(awaited, device);
    }

    fn answer_next(&mut self, awaited: Awaited, device: &DeviceId) {
        let now = self.now();
        match awaited {
            Awaited::Opened => {
                {
                    let mut state = self.shared.lock();
                    state.policy.reopened(device, now);
                    state.policy.answered(Answer::Opened, now);
                }
                // As after the first open: a frame signal the wait took is
                // looked at before the next wait.
                self.more = true;
            }
            Awaited::Failed(kind) => self.failed_next(kind),
            Awaited::Malformed => self.failed_next(CaptureErrorKind::Other),
            Awaited::Ended => {
                self.give_up();
                self.answer(Answer::ChildEnded);
            }
            Awaited::TimedOut => {
                self.give_up();
                self.answer(Answer::StartFailed);
            }
            Awaited::Closing => self.give_up(),
        }
    }

    /// The new child's first loss, published once; given up also while
    /// closing (see `lose`).
    fn failed_next(&mut self, kind: CaptureErrorKind) {
        self.publish_loss(kind);
        self.give_up();
        self.answer(Answer::Failed);
    }
}
