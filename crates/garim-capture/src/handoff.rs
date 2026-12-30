// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame pool and the hand-off from the capture thread to the consumers.
//!
//! A fixed pool of `consumers + 2` BGRA slots is allocated once, at open.
//! On each camera picture the [`Publisher`] takes a slot that only the pool
//! holds, stamps it, converts the picture into it, and puts a handle to it in
//! every consumer's one-slot mailbox, where the newest item replaces a
//! waiting one (the maintainer's decision 9 of 2026-11-30: a bounded
//! hand-off in which frames are dropped rather than queued). A full pool
//! drops the new frame and counts it, as Chromium and libwebrtc do.
//!
//! Invariants:
//! - a slot is written only through `Arc::get_mut`, which succeeds only when
//!   the pool's reference is the only one, so a [`PooledFrame`]'s bytes and
//!   stamp never change while it exists;
//! - a slot whose conversion failed is never put in a mailbox;
//! - every error and the camera's closing reach every mailbox;
//! - nothing here allocates after [`hand_off`] returns.

use std::fmt;
use std::num::NonZeroU8;
use std::sync::atomic::{AtomicU64, Ordering, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use garim_core::{
    CaptureErrorKind, CaptureGeneration, CaptureTime, CapturedFrame, Cover, CoverPlan, Frame,
    FrameBuffer, FrameMut, FrameSize, FrameStamp, OutputFrame, OutputLoan, PixelFormat,
    PolicyConfig, StageError, compose,
};

use crate::convert::{Layout, SourcePicture, centred_crop, write_centred};

/// Asked by a receiver whose wait ended empty: the backend's own error, if
/// it knows one (an unplugged device that sent no notification), else
/// `None` for a plain timeout. Called with no lock held; it must not block.
/// A panic inside it is caught and reported as `capture(Other)`: the hook
/// runs on a consumer thread, which must never unwind past `next_frame`.
pub(crate) type TimeoutHook = Arc<dyn Fn() -> Option<StageError> + Send + Sync>;

/// One consumer's slot: the newest frame or error not yet taken.
struct Mailbox {
    state: Mutex<MailboxState>,
    ready: Condvar,
    /// How many threads are inside `next_frame`'s wait; lets a test publish
    /// only once the receiver is blocked on the `Condvar`.
    #[cfg(test)]
    waiters: std::sync::atomic::AtomicUsize,
}

struct MailboxState {
    item: Option<Result<PooledFrame, StageError>>,
    /// Set when the camera closes; latches every later wait to `Other`.
    closed: bool,
}

impl Mailbox {
    fn new() -> Mailbox {
        Mailbox {
            state: Mutex::new(MailboxState {
                item: None,
                closed: false,
            }),
            ready: Condvar::new(),
            #[cfg(test)]
            waiters: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    /// The guarded `Option` and flag are each written in one statement, so
    /// a panic elsewhere cannot leave them half-updated: a poisoned lock is
    /// safe to recover.
    fn lock(&self) -> MutexGuard<'_, MailboxState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces whatever waits with `item` and wakes the receiver; once the
    /// mailbox is closed `item` is dropped instead, so nothing put after
    /// the close is handed out (a [`Closer`] can close it while the
    /// publisher still puts). The handle let go drops after the lock is
    /// released, so its pool slot is free again.
    fn put(&self, item: Result<PooledFrame, StageError>) {
        let rejected = {
            let mut state = self.lock();
            if state.closed {
                Some(item)
            } else {
                state.item.replace(item)
            }
        };
        self.ready.notify_one();
        drop(rejected);
    }

    #[cfg_attr(
        not(any(
            test,
            feature = "fake",
            target_os = "macos",
            target_os = "linux",
            windows
        )),
        expect(dead_code, reason = "called by the publisher's drop; see `Publisher`")
    )]
    fn close(&self) {
        let replaced = {
            let mut state = self.lock();
            state.closed = true;
            state.item.take()
        };
        self.ready.notify_one();
        drop(replaced);
    }
}

/// A handle to one pooled frame, shared with the other consumers.
///
/// While it exists, [`PooledFrame::frame`] returns the same bytes and the
/// same stamp every time: its pool slot is not written, not handed to the
/// publisher and not freed. It holds no camera buffer, so it may be held
/// across threads and after the camera closes. Dropping it is the only way
/// to release the slot; a consumer that holds more than one starves the
/// pool, and frames are then dropped (it never gets a wrong picture).
pub struct PooledFrame(Arc<CapturedFrame>);

impl PooledFrame {
    /// The frame, valid while the handle is borrowed.
    pub fn frame(&self) -> Frame<'_> {
        self.0.frame()
    }

    /// The frame's stamp.
    pub fn stamp(&self) -> FrameStamp {
        self.0.stamp()
    }
}

/// Prints the stamp, never the pixels.
impl fmt::Debug for PooledFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("PooledFrame").field(&self.stamp()).finish()
    }
}

/// One consumer's end of the hand-off. Moved to one consumer thread; not
/// `Clone`.
pub struct FrameReceiver {
    mailbox: Arc<Mailbox>,
    on_timeout: Option<TimeoutHook>,
}

impl FrameReceiver {
    /// The newest frame or error published since the last call, waiting at
    /// most `timeout` for one; `Duration::ZERO` polls. Taking an item
    /// empties the mailbox, so each error is reported once and frames
    /// published in between are skipped, never queued.
    ///
    /// Drop the previous handle before calling: one held across the wait
    /// keeps a slot busy and can make the publisher drop a frame.
    ///
    /// Fails with the error the backend stored (each with its kind's
    /// recovery); with `capture(Timeout)` (`Retry`) when nothing arrived in
    /// time, unless the backend names a better error for the silence; and
    /// with `capture(Other)` on every call after the camera closed or when
    /// the backend's check of the silence panicked.
    ///
    /// Under newest-wins an error followed by a frame before this call is
    /// not seen: the frame replaces it. That frame carries a new generation,
    /// so a plan made before the error does not apply to it.
    pub fn next_frame(&mut self, timeout: Duration) -> Result<PooledFrame, StageError> {
        let mailbox = &*self.mailbox;
        let state = mailbox.lock();
        #[cfg(test)]
        mailbox
            .waiters
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (mut state, _) = mailbox
            .ready
            .wait_timeout_while(state, timeout, |s| s.item.is_none() && !s.closed)
            .unwrap_or_else(PoisonError::into_inner);
        #[cfg(test)]
        mailbox
            .waiters
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(item) = state.item.take() {
            return item;
        }
        if state.closed {
            return Err(StageError::capture(CaptureErrorKind::Other));
        }
        drop(state);
        let hooked = self.on_timeout.as_ref().and_then(ask);
        Err(hooked.unwrap_or(StageError::capture(CaptureErrorKind::Timeout)))
    }
}

/// Runs `hook`, turning a panic into `capture(Other)`.
fn ask(hook: &TimeoutHook) -> Option<StageError> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook()))
        .unwrap_or(Some(StageError::capture(CaptureErrorKind::Other)))
}

impl fmt::Debug for FrameReceiver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FrameReceiver").finish_non_exhaustive()
    }
}

/// The generation in progress and the source it belongs to.
#[derive(Clone, Copy)]
struct Current {
    generation: CaptureGeneration,
    source: (Layout, FrameSize),
}

/// What the filler of a slot ([`Publisher::publish_with`]) decided.
#[cfg_attr(
    not(any(test, feature = "fake", target_os = "macos", windows)),
    expect(
        dead_code,
        reason = "only the capture process's host calls it, which no product path uses yet on this system (ADR-0032)"
    )
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Fill {
    /// The slot holds a whole frame: hand it on.
    Keep,
    /// The slot must not be used (a copy that tore): it stays free.
    Abandon,
}

/// How a [`Publisher::publish_with`] ended.
#[cfg_attr(
    not(any(test, feature = "fake", target_os = "macos", windows)),
    expect(
        dead_code,
        reason = "only the capture process's host calls it, which no product path uses yet on this system (ADR-0032)"
    )
)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Published {
    /// The frame was handed to every consumer.
    Handed,
    /// The filler abandoned the slot; nothing was handed on.
    Abandoned,
    /// Every slot was held; the filler was not called; counted as a drop.
    Dropped,
}

/// The capture thread's end of the hand-off: owns the pool and puts frames
/// and errors in every mailbox. Dropping it closes every mailbox.
#[cfg_attr(
    not(any(
        test,
        feature = "fake",
        target_os = "macos",
        target_os = "linux",
        windows
    )),
    expect(dead_code, reason = "the first system backend (A6 task 2) calls it")
)]
pub(crate) struct Publisher {
    slots: Box<[Arc<CapturedFrame>]>,
    mailboxes: Box<[Arc<Mailbox>]>,
    output_size: FrameSize,
    current: Option<Current>,
    next_sequence: u64,
    dropped: u64,
    /// Frames handed to the mailboxes; shared, so a backend can tell from
    /// another thread whether frames still arrive.
    published: Arc<AtomicU64>,
    /// `published` at the last error put in the mailboxes; shared, so a
    /// backend can also set it (a receiver's timeout, a restart).
    mark: Arc<AtomicU64>,
    /// Errors put in the mailboxes; shared, so a backend can tell from
    /// another thread whether the stream has answered since a moment.
    failed: Arc<AtomicU64>,
}

/// Allocates the pool and the mailboxes for `consumers` consumers of frames
/// of `output_size`, and returns the publisher and one receiver per
/// consumer. `on_timeout` is shared by the receivers.
///
/// Fails with `capture(FormatNotOffered)` when a side of `output_size` is
/// odd (4:2:0 and 4:2:2 pictures cannot be cropped to it), and with
/// `capture(Other)` when a slot cannot be allocated.
#[cfg_attr(
    not(any(
        test,
        feature = "fake",
        target_os = "macos",
        target_os = "linux",
        windows
    )),
    expect(dead_code, reason = "the first system backend (A6 task 2) calls it")
)]
pub(crate) fn hand_off(
    output_size: FrameSize,
    consumers: NonZeroU8,
    on_timeout: Option<TimeoutHook>,
) -> Result<(Publisher, Vec<FrameReceiver>), StageError> {
    if output_size.width() % 2 == 1 || output_size.height() % 2 == 1 {
        return Err(StageError::capture(CaptureErrorKind::FormatNotOffered));
    }
    let consumers = usize::from(consumers.get());
    let slots = (0..consumers + 2)
        .map(|_| empty_slot(output_size))
        .collect::<Result<Box<[_]>, _>>()?;
    let mailboxes: Box<[_]> = (0..consumers).map(|_| Arc::new(Mailbox::new())).collect();
    for mailbox in &mailboxes {
        // On Apple systems std's `Mutex` and `Condvar` box their pthread
        // primitive on first use; using each once here keeps that
        // allocation out of the frame path.
        drop(mailbox.lock());
        mailbox.ready.notify_one();
    }
    let receivers = mailboxes
        .iter()
        .map(|mailbox| FrameReceiver {
            mailbox: Arc::clone(mailbox),
            on_timeout: on_timeout.clone(),
        })
        .collect();
    let publisher = Publisher {
        slots,
        mailboxes,
        output_size,
        current: None,
        next_sequence: 0,
        dropped: 0,
        published: Arc::new(AtomicU64::new(0)),
        mark: Arc::new(AtomicU64::new(0)),
        failed: Arc::new(AtomicU64::new(0)),
    };
    Ok((publisher, receivers))
}

/// A zeroed slot. Its placeholder stamp is never published: a slot is
/// published only after `rewrite`.
fn empty_slot(size: FrameSize) -> Result<Arc<CapturedFrame>, StageError> {
    let buffer = FrameBuffer::new(PixelFormat::Bgra8, size)
        .map_err(|_| StageError::capture(CaptureErrorKind::Other))?;
    let time = CaptureTime::from_duration(Duration::ZERO);
    Ok(Arc::new(CapturedFrame::new(
        buffer,
        CaptureGeneration::next(),
        0,
        time,
    )))
}

#[cfg_attr(
    not(any(
        test,
        feature = "fake",
        target_os = "macos",
        target_os = "linux",
        windows
    )),
    expect(dead_code, reason = "the first system backend (A6 task 2) calls it")
)]
impl Publisher {
    /// Converts `picture`, which arrived at `time`, into a free slot and
    /// hands it to every consumer. On the capture thread, once per picture.
    ///
    /// A picture whose layout or size differs from the last starts a new
    /// generation. One with no centred crop to the output size fails every
    /// mailbox with `capture(FormatNotOffered)`; one whose planes do not
    /// hold it fails them with `capture(Other)`. With no free slot the
    /// picture is dropped unconverted and counted.
    pub(crate) fn publish(&mut self, picture: &SourcePicture<'_>, time: CaptureTime) {
        if centred_crop(picture.size, self.output_size).is_none() {
            self.fail(StageError::capture(CaptureErrorKind::FormatNotOffered));
            return;
        }
        let source = (picture.planes.layout(), picture.size);
        if self.current.is_some_and(|current| current.source != source) {
            self.current = None;
        }
        let Some(index) = self.free_slot() else {
            self.dropped = self.dropped.wrapping_add(1);
            return;
        };
        let generation = self.generation_for(source);
        let sequence = self.next_sequence;
        let Some(slot) = self.slots.get_mut(index).and_then(Arc::get_mut) else {
            return;
        };
        if let Err(error) = write_centred(picture, slot.rewrite(generation, sequence, time)) {
            self.fail(error);
            return;
        }
        self.next_sequence = sequence.wrapping_add(1);
        if let Some(slot) = self.slots.get(index) {
            for mailbox in &self.mailboxes {
                mailbox.put(Ok(PooledFrame(Arc::clone(slot))));
            }
            self.published.fetch_add(1, Relaxed);
        }
    }

    /// Puts `error` in every mailbox, displacing a waiting frame, and makes
    /// the next frame start a new generation. Sets the mark to the count of
    /// frames handed over, so every error, a refused picture's included,
    /// marks the stream as not delivering until the next frame.
    pub(crate) fn fail(&mut self, error: StageError) {
        self.current = None;
        self.mark
            .store(self.published.load(Relaxed), Ordering::SeqCst);
        self.failed.fetch_add(1, Relaxed);
        for mailbox in &self.mailboxes {
            mailbox.put(Err(error));
        }
    }

    /// Takes a free slot as [`Publisher::publish`] does, stamped `time`,
    /// and lets `fill` write the whole frame into it. On [`Fill::Keep`] the
    /// slot is handed to every consumer as the next frame of the current
    /// generation; on [`Fill::Abandon`] it stays free and the sequence
    /// number does not advance. With no free slot `fill` is not called and
    /// the drop is counted. The frames are BGRA at the output size, so
    /// only [`Publisher::fail`] and [`Publisher::new_generation`] start a
    /// new generation here. On the capture thread; allocates nothing.
    #[cfg_attr(
        not(any(test, feature = "fake", target_os = "macos", windows)),
        expect(
            dead_code,
            reason = "only the capture process's host calls it, which no product path uses yet on this system (ADR-0032)"
        )
    )]
    pub(crate) fn publish_with(
        &mut self,
        time: CaptureTime,
        fill: impl FnOnce(FrameMut<'_>) -> Fill,
    ) -> Published {
        let Some(index) = self.free_slot() else {
            self.dropped = self.dropped.wrapping_add(1);
            return Published::Dropped;
        };
        let generation = self.generation_for((Layout::Bgra, self.output_size));
        let sequence = self.next_sequence;
        let Some(slot) = self.slots.get_mut(index).and_then(Arc::get_mut) else {
            return Published::Abandoned;
        };
        if fill(slot.rewrite(generation, sequence, time)) == Fill::Abandon {
            return Published::Abandoned;
        }
        self.next_sequence = sequence.wrapping_add(1);
        if let Some(slot) = self.slots.get(index) {
            for mailbox in &self.mailboxes {
                mailbox.put(Ok(PooledFrame(Arc::clone(slot))));
            }
            self.published.fetch_add(1, Relaxed);
        }
        Published::Handed
    }

    /// Makes the next frame start a new generation, as [`Publisher::fail`]
    /// does, with no error to the receivers and no count moved.
    #[cfg_attr(
        not(any(test, feature = "fake", target_os = "macos", windows)),
        expect(
            dead_code,
            reason = "only the capture process's host calls it, which no product path uses yet on this system (ADR-0032)"
        )
    )]
    pub(crate) fn new_generation(&mut self) {
        self.current = None;
    }

    /// Pictures dropped because every slot was held.
    pub(crate) fn dropped_frames(&self) -> u64 {
        self.dropped
    }

    /// The count of frames handed to the mailboxes, which grows by one per
    /// frame handed over; a dropped or refused picture is not counted.
    /// Wraps at `u64::MAX`, which no camera reaches.
    #[cfg_attr(
        not(any(test, target_os = "macos", target_os = "linux", target_os = "windows")),
        expect(dead_code, reason = "no backend reads it on this system")
    )]
    pub(crate) fn published(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.published)
    }

    /// The count of frames handed over at the last error ([`Publisher::fail`]);
    /// a frame handed over since means frames arrive again. Others may set
    /// it too, to the same kind of value.
    #[cfg_attr(
        not(any(test, target_os = "macos", target_os = "linux", target_os = "windows")),
        expect(dead_code, reason = "no backend reads it on this system")
    )]
    pub(crate) fn mark(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.mark)
    }

    /// The count of errors put in the mailboxes ([`Publisher::fail`], a
    /// refused picture's included); one per error, none per frame. Wraps
    /// at `u64::MAX`, which no camera reaches.
    #[cfg_attr(
        not(any(test, target_os = "macos", target_os = "linux", target_os = "windows")),
        expect(dead_code, reason = "no backend reads it on this system")
    )]
    pub(crate) fn failed(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.failed)
    }

    /// The first slot only the pool holds (libwebrtc's `HasOneRef`).
    fn free_slot(&mut self) -> Option<usize> {
        self.slots
            .iter_mut()
            .position(|slot| Arc::get_mut(slot).is_some())
    }

    /// The generation for a frame from `source`, starting a new one (at
    /// sequence 0) when none is in progress.
    fn generation_for(&mut self, source: (Layout, FrameSize)) -> CaptureGeneration {
        match self.current {
            Some(current) => current.generation,
            None => {
                let generation = CaptureGeneration::next();
                self.current = Some(Current { generation, source });
                self.next_sequence = 0;
                generation
            }
        }
    }
}

impl Drop for Publisher {
    fn drop(&mut self) {
        for mailbox in &self.mailboxes {
            mailbox.close();
        }
        tracing::debug!(dropped = self.dropped, "capture closed");
    }
}

/// Closes a publisher's mailboxes from another thread, as the publisher's
/// drop does, while the publisher itself lives on: for a camera whose
/// publisher belongs to a thread that ends later (the capture process's
/// reader), so that its end closes the receivers before it returns.
///
/// After [`Closer::close`] returned, every [`FrameReceiver::next_frame`]
/// call that begins gets `capture(Other)`, a frame waiting in the mailbox
/// included; whatever the publisher puts later is dropped. A frame taken
/// before is the taker's.
#[cfg_attr(
    not(any(
        test,
        feature = "fake",
        target_os = "macos",
        target_os = "linux",
        windows
    )),
    expect(
        dead_code,
        reason = "only the capture process's host closes through it (ADR-0032)"
    )
)]
pub(crate) struct Closer(Box<[Arc<Mailbox>]>);

#[cfg_attr(
    not(any(
        test,
        feature = "fake",
        target_os = "macos",
        target_os = "linux",
        windows
    )),
    expect(
        dead_code,
        reason = "only the capture process's host closes through it (ADR-0032)"
    )
)]
impl Closer {
    /// Marks every mailbox closed and lets go of what waits in it; may be
    /// called again, and before or after the publisher's drop.
    pub(crate) fn close(&self) {
        for mailbox in &self.0 {
            mailbox.close();
        }
    }
}

#[cfg_attr(
    not(any(
        test,
        feature = "fake",
        target_os = "macos",
        target_os = "linux",
        windows
    )),
    expect(
        dead_code,
        reason = "only the capture process's host closes through it (ADR-0032)"
    )
)]
impl Publisher {
    /// A [`Closer`] of this publisher's mailboxes; allocates, so it is
    /// taken once, at open.
    pub(crate) fn closer(&self) -> Closer {
        Closer(self.mailboxes.iter().map(Arc::clone).collect())
    }
}

/// The publisher's three counters, cloned once at open; they survive every
/// reopen, since the publisher does.
#[derive(Clone)]
pub struct Counts {
    published: Arc<AtomicU64>,
    #[cfg_attr(
        not(any(
            windows,
            target_os = "macos",
            test,
            feature = "fake",
            feature = "helper"
        )),
        expect(
            dead_code,
            reason = "the Windows and macOS reopen rules and the fake policy read it"
        )
    )]
    failed: Arc<AtomicU64>,
    mark: Arc<AtomicU64>,
}

impl Counts {
    /// The counts of `publisher`.
    pub(crate) fn of(publisher: &Publisher) -> Counts {
        Counts {
            published: publisher.published(),
            failed: publisher.failed(),
            mark: publisher.mark(),
        }
    }

    /// `(published, failed)`.
    #[cfg_attr(
        not(any(
            windows,
            target_os = "macos",
            test,
            feature = "fake",
            feature = "helper"
        )),
        expect(
            dead_code,
            reason = "the Windows and macOS reopen rules and the fake policy read it"
        )
    )]
    pub(crate) fn now(&self) -> (u64, u64) {
        (
            self.published.load(Ordering::SeqCst),
            self.failed.load(Ordering::SeqCst),
        )
    }

    /// A frame was handed over since the last error, timeout or reopen.
    ///
    /// A frame is handed to the mailboxes before it is counted, so a
    /// receiver may hold a frame the count does not show yet, never the
    /// reverse: a request that lands in that instant after the first frame
    /// since a mark is judged not delivering, and the next frame closes it.
    #[cfg_attr(
        not(any(windows, target_os = "macos", test)),
        expect(dead_code, reason = "only the Windows and macOS reopen rules read it")
    )]
    pub(crate) fn delivering(&self) -> bool {
        self.published.load(Ordering::SeqCst) > self.mark.load(Ordering::SeqCst)
    }

    /// Moves the mark up to the frames handed over, never back: a plain
    /// store could put back a newer mark `Publisher::fail` stored
    /// meanwhile (as `macos/delegate.rs` `mark_at`).
    #[cfg_attr(
        not(any(
            windows,
            target_os = "macos",
            test,
            feature = "fake",
            feature = "helper"
        )),
        expect(
            dead_code,
            reason = "the Windows and macOS reopen rules and the fake policy read it"
        )
    )]
    pub(crate) fn mark_not_delivering(&self) {
        self.mark
            .fetch_max(self.published.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

/// The output frame for what [`FrameReceiver::next_frame`] returned: the
/// neutral frame for any error, else [`compose`] of the frame under `plan`
/// (which itself falls back to the neutral frame for a plan made for
/// another frame). Never hands on a frame without `compose`'s checks.
pub fn output_for<'a>(
    next: &Result<PooledFrame, StageError>,
    plan: &CoverPlan,
    config: &PolicyConfig,
    cover: &mut dyn Cover,
    out: OutputLoan<'a>,
) -> OutputFrame<'a> {
    match next {
        Ok(frame) => compose(frame.frame(), plan, config, cover, out),
        Err(_) => OutputFrame::neutral(out),
    }
}

#[cfg(test)]
mod tests;
