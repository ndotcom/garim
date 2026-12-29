// SPDX-License-Identifier: GPL-3.0-or-later
//! The Source Reader's callback in asynchronous mode: what Media
//! Foundation's work-queue threads run for each sample, and the state they
//! share with the owner thread and the timeout hook.
//!
//! The state is in two layers. One [`Shared`] lives as long as the camera:
//! the publisher, the layout, the counters, the lost word and the number of
//! the current session. Each reader the owner builds gets a fresh
//! [`Session`] of its own (its number, `stopped`, `pending`, the running
//! count and the flush), held by that reader's callback object, so a late
//! callback of a reader a reopen replaced writes only its own session's
//! cells. Where the layers meet, the session number decides: `publish` and
//! `lose` compare it with the current one under the publisher's lock, which
//! the owner advances under that same lock (`Shared::advance`), and the
//! reader slot holds the number beside the reader, compared under the
//! slot's lock. No project read fences an old reader's callbacks on a
//! restart; holding one lock across a delivery is Chromium's idea
//! (`media/capture/video/win/video_capture_device_mf_win.cc` L847-911 at
//! 7d89ae6), applied here to the session number.
//!
//! Invariants:
//! - the next sample is requested only while the reader slot's lock is
//!   held, and only for the session whose number is beside the reader, while
//!   that session is not stopped and the camera's drop has not begun;
//! - a callback entered again on a thread already inside one never takes a
//!   lock: it stops its session and stores why the stream is lost, and the
//!   stream ends through the timeout hook instead of deadlocking;
//! - every callback body runs inside `catch_unwind`: a panic publishes
//!   nothing, stops its session, stores `Other` as lost for it (unless a
//!   kind is stored already), fails the receivers and returns;
//! - every error that ends a session (`lose`) stops it as well, so no later
//!   callback of it publishes or requests;
//! - an old session neither publishes, fails the receivers, marks the lost
//!   word of the current session, nor drives the current reader;
//! - the first kind stored for a session stays, and the receivers and the
//!   timeout hook both report that kind;
//! - every lock is taken with poison recovered: each write under one is a
//!   single statement or a `Publisher` call that leaves it consistent;
//! - nothing here allocates per sample.
//!
//! Microsoft (Requests in "Using the Source Reader in Asynchronous Mode")
//! calls these methods from worker threads, so the state is atomics and
//! mutexes only.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use ::windows::Win32::Media::MediaFoundation::{
    IMFMediaEvent, IMFSample, IMFSourceReader, IMFSourceReaderCallback,
    IMFSourceReaderCallback_Impl, MF_E_HW_MFT_FAILED_START_STREAMING, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_FLAG,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED,
    MF_SOURCE_READERF_STREAMTICK,
};
use ::windows::core::{HRESULT, Ref};
use garim_core::{CaptureErrorKind, CaptureTime, StageError};
use windows_core::implement;

use super::available::Ready;
use super::clock::capture_now;
use super::owner::Configured;
use super::reopen::Counts;
use super::sample::with_picture;
use super::types::{SampleLayout, sample_layout};
use crate::handoff::{Publisher, TimeoutHook};

/// What a failing `OnReadSample` status says about the camera: `Busy` for
/// `MF_E_HW_MFT_FAILED_START_STREAMING`, `Other` for every other status.
///
/// Measured on Windows 11 with a Logitech C922: a camera that another
/// program already streams still opens, and the first `OnReadSample` then
/// carries this status with the reader's error flag.
///
/// `Busy` is the W3C Media Capture and Streams bucket `NotReadableError`,
/// which getUserMedia's algorithm gives a lock by another program as one
/// example of (<https://w3c.github.io/mediacapture-main/>): "If a hardware
/// error such as an OS/program/webpage lock prevents access, remove the
/// corresponding candidate from finalSet. If finalSet has no candidates of
/// type kind, reject p with a new DOMException object whose name attribute
/// has the value "NotReadableError"".
///
/// This code cannot tell another program's lock from a start failure of
/// the hardware itself: of this status, Microsoft's hardware certification
/// page for the Media Foundation multiple-camera stress test says
/// "Multiple cameras might prevent each other from streaming due to bus
/// allocation failure"
/// (<https://learn.microsoft.com/en-us/previous-versions/windows/hardware/hck/jj124101(v=vs.85)>).
/// Both are the same bucket. Chromium says of the same status "This may
/// indicate that the camera is in use by another application" and asks
/// `IMFSensorActivityMonitor` whether another process streams
/// (`media/capture/video/win/video_capture_device_mf_win.cc` L2617-2645 at
/// 697e9073); either outcome reaches the web as `NotReadableError`.
/// Asking that monitor here would tell the two causes apart; it is not
/// done because both read `Busy` (`NotReadableError`), so nothing the host
/// shows would change.
///
/// `MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED` and `MF_E_VIDEO_DEVICE_LOCKED`
/// are not mapped: neither was observed.
pub(crate) fn kind_of_status(status: HRESULT) -> CaptureErrorKind {
    if status == MF_E_HW_MFT_FAILED_START_STREAMING {
        CaptureErrorKind::Busy
    } else {
        CaptureErrorKind::Other
    }
}

/// Why a session's stream ended, and which session is current: shared by
/// the callbacks, the owner thread and the timeout hook, which exists
/// before the publisher does. Lock-free, so a re-entered callback, which
/// must take none of Garim's locks, may store a kind.
///
/// The first kind stored for a session stays: the first error is the
/// cause, and the errors after it are its consequences. Go's `errgroup`
/// `Group.Wait` likewise "returns the first non-nil error (if any) from
/// them" (<https://pkg.go.dev/golang.org/x/sync/errgroup>), and Java's
/// `CompletableFuture.completeExceptionally` acts only "If not already
/// completed"
/// (<https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/util/concurrent/CompletableFuture.html>).
/// The receivers' mailbox (`handoff.rs`) is newest-wins instead; the two
/// agree because `lose` sends the kind stored here, not the one it was
/// given.
///
/// A kind belongs to one session, so a reopen needs no reset: a kind of
/// another session reads as none, and an old session's late error cannot
/// mark the current one.
#[derive(Default)]
pub(crate) struct Lost {
    /// `(session << 8) | code`; code 0 is "not lost", 1 to 6 the kinds.
    /// Wraps after 2^56 sessions, which no camera reaches (one per reopen).
    word: AtomicU64,
    /// The current session's number; advanced by the owner thread only,
    /// under the publisher's lock (`Shared::advance`).
    current: AtomicU64,
}

impl Lost {
    /// Stores `kind` for `session` unless a kind is stored for it already
    /// (the first error is the cause) or the word holds a later session's.
    /// Returns the kind stored for `session`: `kind`, or the earlier one.
    pub(crate) fn set(&self, session: u64, kind: CaptureErrorKind) -> CaptureErrorKind {
        let mut word = self.word.load(SeqCst);
        loop {
            let held = word >> 8;
            if held > session {
                return kind;
            }
            if let Some(stored) = kind_of_code(word & 0xFF).filter(|_| held == session) {
                return stored;
            }
            let new = (session << 8) | code(kind);
            match self.word.compare_exchange_weak(word, new, SeqCst, SeqCst) {
                Ok(_) => return kind,
                Err(now) => word = now,
            }
        }
    }

    /// The current session's kind, or `None` while it is not lost.
    pub(crate) fn get(&self) -> Option<CaptureErrorKind> {
        let word = self.word.load(SeqCst);
        if word >> 8 != self.current() {
            return None;
        }
        kind_of_code(word & 0xFF)
    }

    /// The current session's number.
    pub(crate) fn current(&self) -> u64 {
        self.current.load(SeqCst)
    }

    /// Makes the next session current; each caller holds the lock that
    /// excludes the other writers of its value: the owner thread the
    /// publisher's lock (`Shared::advance`), the capture process's host its
    /// own lock (the process policy's `acted`).
    pub(crate) fn advance(&self) {
        self.current.fetch_add(1, SeqCst);
    }
}

/// Each kind's code in the lost word, 0 being "not lost" and every code
/// below 256. Both directions come from this one list, and `code`'s match
/// is exhaustive, so a new kind does not compile until it has its line
/// here.
macro_rules! lost_codes {
    ($($kind:ident = $code:literal),+ $(,)?) => {
        fn code(kind: CaptureErrorKind) -> u64 {
            match kind {
                $(CaptureErrorKind::$kind => $code,)+
            }
        }

        /// The kind of `code`, `None` for 0 ("not lost") or an unknown code.
        fn kind_of_code(code: u64) -> Option<CaptureErrorKind> {
            match code {
                $($code => Some(CaptureErrorKind::$kind),)+
                _ => None,
            }
        }
    };
}

lost_codes! {
    Permission = 1,
    NotFound = 2,
    Busy = 3,
    FormatNotOffered = 4,
    Timeout = 5,
    Other = 6,
    NoCamera = 7,
    ProcessNotStarted = 8,
}

/// One session's cells: made fresh by the owner thread for each reader it
/// builds and held by that reader's callback object; written only by that
/// callback and the owner, so a late callback of an old reader cannot stop,
/// un-pend or flush a newer session.
///
/// `stopped` and `running` are a Dekker pair: the owner stores `stopped`
/// and then reads `running` (`wait_drained`), a callback adds itself to
/// `running` and then reads `stopped` (`read_sample`). Both are `SeqCst`,
/// so either the owner sees the callback counted or the callback sees the
/// stop; the session comparison under the publisher's lock is the
/// backstop.
pub(crate) struct Session {
    number: u64,
    /// Set by the owner before a drain, by `lose`, or by a re-entered
    /// callback.
    stopped: AtomicBool,
    /// A `ReadSample` was made whose `OnReadSample` has not come yet.
    pending: AtomicBool,
    /// `OnReadSample` calls of this session running now, on any thread.
    running: AtomicUsize,
    /// Set by this session's `OnFlush`; with `changed`, what a drain waits
    /// on. A callback that leaves a stopped session also notifies it.
    flushed: Mutex<bool>,
    changed: Condvar,
    /// A sample of this session was read (`publish`): under scaling, only
    /// the first sample's refusal ends the session; the event of a scaled
    /// session's type change says whether one had been read.
    read_one: AtomicBool,
}

impl Session {
    pub(crate) fn new(number: u64) -> Session {
        Session {
            number,
            stopped: AtomicBool::new(false),
            pending: AtomicBool::new(false),
            running: AtomicUsize::new(0),
            flushed: Mutex::new(false),
            changed: Condvar::new(),
            read_one: AtomicBool::new(false),
        }
    }

    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    /// No callback of this session publishes or requests after it sees
    /// this.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, SeqCst);
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stopped.load(SeqCst)
    }

    /// Whether a `ReadSample` is outstanding (no `OnReadSample` for it yet).
    pub(crate) fn pending(&self) -> bool {
        self.pending.load(Acquire)
    }

    /// How many `OnReadSample` calls of this session are running now.
    #[cfg(test)]
    pub(crate) fn running(&self) -> usize {
        self.running.load(SeqCst)
    }

    /// Whether `OnFlush` has come.
    #[cfg(test)]
    pub(crate) fn flushed(&self) -> bool {
        *lock(&self.flushed)
    }

    /// `OnFlush`'s body: marks the flush come and wakes the drain.
    pub(crate) fn note_flushed(&self) {
        *lock(&self.flushed) = true;
        self.changed.notify_all();
    }

    /// Waits up to `bound` until this session's flush has come and none of
    /// its callbacks runs; whether both hold. Microsoft says `OnFlush` is
    /// "called when the IMFSourceReader::Flush method completes"
    /// (`IMFSourceReaderCallback::OnFlush`) and nothing about a callback
    /// already running, so the running count is waited for too.
    ///
    /// No wake-up is lost: the predicate is read holding the flush's
    /// mutex; `leave` takes that mutex before it notifies; and a `leave`
    /// that read `stopped` as false comes before the owner's stop in the
    /// `SeqCst` order, so the owner's later read sees the lower count.
    pub(crate) fn wait_drained(&self, bound: Duration) -> bool {
        self.wait(bound, true)
    }

    /// Waits up to `bound` until none of this session's callbacks runs,
    /// with no flush to wait for (a refused one); whether that holds.
    pub(crate) fn wait_idle(&self, bound: Duration) -> bool {
        self.wait(bound, false)
    }

    fn wait(&self, bound: Duration, for_flush: bool) -> bool {
        let held = |flushed: &bool| (*flushed || !for_flush) && self.running.load(SeqCst) == 0;
        let flushed = lock(&self.flushed);
        let (flushed, _) = self
            .changed
            .wait_timeout_while(flushed, bound, |flushed| !held(flushed))
            .unwrap_or_else(PoisonError::into_inner);
        held(&flushed)
    }

    /// Counts a callback out. Only after a stop does anyone wait, so the
    /// frame path takes no lock here.
    fn leave(&self) {
        if self.running.fetch_sub(1, SeqCst) == 1 && self.stopped.load(SeqCst) {
            drop(lock(&self.flushed));
            self.changed.notify_all();
        }
    }
}

/// The Source Reader, shareable with the callback's threads.
pub(crate) struct Reader(pub(crate) IMFSourceReader);

// SAFETY: the `windows` crate leaves COM interfaces `!Send` and `!Sync`
// only because it cannot know their apartment. This reader is created on
// a thread in the multithreaded apartment and is only ever called from
// such threads: the owner thread and Media Foundation's work-queue
// threads, which "always have multithreaded apartment (MTA) threads"; and
// "All Media Foundation components must be thread-safe" and "cannot be STA
// objects" (Microsoft Learn, "Media Foundation and COM"). The owner thread
// (`owner.rs`, `start`) creates the reader only after
// `CoInitializeEx(COINIT_MULTITHREADED)` succeeded, and fails the open
// otherwise (tested by
// `the_owner_thread_fails_outside_the_multithreaded_apartment`). Calls are
// serialised besides: the owner thread configures the reader before it
// enters `Shared`'s slot; while it is in the slot, beside its session's
// number, every call to it is made under the slot's mutex; once taken out
// only the owner thread holds it. The owner's first request of a session
// is made under that mutex too, and relies on asynchronous delivery: Media
// Foundation runs `OnReadSample` on its work-queue threads, never
// synchronously inside that `ReadSample` on the owner thread (a callback
// re-entered on a callback thread is handled by `INSIDE`).
// Nothing else in the backend is shared this way: the activation object
// and the media source never leave the owner thread.
unsafe impl Send for Reader {}
// SAFETY: as for `Send` above: Media Foundation components are
// thread-safe, and calls through `Shared` are serialised by the slot mutex.
unsafe impl Sync for Reader {}

/// Who the callback asks for the next sample: the reader, or in tests a
/// script that counts, blocks or calls the callback back.
pub(crate) enum Requester {
    Reader(Reader),
    #[cfg(test)]
    Scripted(Script),
}

/// A requester for tests: `on_request` stands for `ReadSample`,
/// `on_flush` for `Flush`, `current` for the layout of the reader's
/// current type.
#[cfg(test)]
pub(crate) struct Script {
    pub(crate) on_request: Box<dyn Fn() -> ::windows::core::Result<()> + Send + Sync>,
    pub(crate) on_flush: Box<dyn Fn() -> ::windows::core::Result<()> + Send + Sync>,
    pub(crate) current: Option<SampleLayout>,
}

/// Requests and flushes that succeed and do nothing else (no `OnFlush`
/// follows the flush), and no current type.
#[cfg(test)]
impl Default for Script {
    fn default() -> Script {
        Script {
            on_request: Box::new(|| Ok(())),
            on_flush: Box::new(|| Ok(())),
            current: None,
        }
    }
}

impl Requester {
    /// Asks for the next sample of the first video stream. In asynchronous
    /// mode `ReadSample` "returns immediately" (Microsoft Learn).
    fn request(&self) -> ::windows::core::Result<()> {
        match self {
            Requester::Reader(reader) => {
                let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0.cast_unsigned();
                // SAFETY: the reader is live while the slot holds it; in
                // asynchronous mode every out-pointer must be null (None).
                unsafe { reader.0.ReadSample(stream, 0, None, None, None, None) }
            }
            #[cfg(test)]
            Requester::Scripted(script) => (script.on_request)(),
        }
    }

    /// Asks the reader to drop every pending request; `OnFlush` follows
    /// on one of Media Foundation's threads when the call succeeds.
    pub(crate) fn flush(&self) -> ::windows::core::Result<()> {
        match self {
            Requester::Reader(reader) => {
                let all = MF_SOURCE_READER_ALL_STREAMS.0.cast_unsigned();
                // SAFETY: the reader is live while the caller holds it.
                unsafe { reader.0.Flush(all) }
            }
            #[cfg(test)]
            Requester::Scripted(script) => (script.on_flush)(),
        }
    }

    /// The layout of the current type, or `None` when it cannot be read or
    /// the frame path cannot read its samples.
    fn current_layout(&self, ready: Ready) -> Option<SampleLayout> {
        match self {
            Requester::Reader(reader) => {
                let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0.cast_unsigned();
                // SAFETY: the reader is live while the slot holds it.
                let current = unsafe { reader.0.GetCurrentMediaType(stream) }.ok()?;
                sample_layout(ready, &current)
            }
            #[cfg(test)]
            Requester::Scripted(script) => script.current,
        }
    }
}

/// Where the tests stall a callback (test builds only).
#[cfg(test)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Stall {
    /// At the very start, before the callback counts itself as running.
    Entered,
    /// After the count, before the stop is read.
    Counted,
    /// Just before `publish` or `lose` takes the publisher's lock.
    Publishing,
}

/// What the callback's threads, the owner thread and the timeout hook
/// share for the camera's whole life, across every reopen. Counters are
/// `Relaxed`: read for diagnostics only.
pub(crate) struct Shared {
    ready: Ready,
    /// `None` once closed; a late callback publishes nothing.
    publisher: Mutex<Option<Publisher>>,
    /// The current reader and its session's number; `None` before open,
    /// between a reopen's take and its build, and from close on.
    pub(crate) reader: Mutex<Option<(u64, Requester)>>,
    /// How samples of the current type are read.
    layout: Mutex<SampleLayout>,
    /// The configuration of the current session, for the diagnostics;
    /// `Some` from the first session's first request on.
    configured: Mutex<Option<Configured>>,
    /// The current session reads pictures the Source Reader's video
    /// processor scaled (`Configured::scaled`); written with the layout,
    /// before the session's first request.
    scaled: AtomicBool,
    /// The camera's drop has begun (the owner's `close_asked`): no sample
    /// is requested from then on.
    closed: Arc<AtomicBool>,
    /// A sample reached `publish` while the publisher was in place and its
    /// session was current (set before the sample is read, so a refused
    /// sample counts; a callback after the publisher was taken does not).
    /// Cleared when a reopen advances the session. A refused sample counts
    /// because `Diagnostics::last_buffer_code` names "the last buffer that
    /// arrived", as the other two backends record it, before the buffer is
    /// checked: `macos/delegate.rs` `on_pixel_buffer` stores the code
    /// (`note_code`) and the matrix before the buffer is locked, and
    /// `linux/stream.rs` `dequeue` sets `seen` once a dequeued buffer's
    /// index is known, before the picture is read or refused.
    arrived: AtomicBool,
    /// Why a session ended, and which session is current; shared with the
    /// timeout hook.
    lost: Arc<Lost>,
    /// Samples the frame path could not read, over every session.
    pub(crate) skipped: AtomicU64,
    /// Callbacks entered on a thread already inside one, over every session.
    pub(crate) re_entered: AtomicU64,
    /// Run at the callback's stall points with the session's number (tests
    /// block it there). `OnceLock::get` takes no lock and allocates nothing.
    #[cfg(test)]
    pub(crate) stall: OnceLock<Box<dyn Fn(Stall, u64) + Send + Sync>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(crate) fn new(
        ready: Ready,
        publisher: Publisher,
        layout: SampleLayout,
        lost: Arc<Lost>,
        closed: Arc<AtomicBool>,
    ) -> Shared {
        Shared {
            ready,
            publisher: Mutex::new(Some(publisher)),
            reader: Mutex::new(None),
            layout: Mutex::new(layout),
            configured: Mutex::new(None),
            scaled: AtomicBool::new(false),
            closed,
            arrived: AtomicBool::new(false),
            lost,
            skipped: AtomicU64::new(0),
            re_entered: AtomicU64::new(0),
            #[cfg(test)]
            stall: OnceLock::new(),
        }
    }

    #[cfg(test)]
    fn stall_at(&self, at: Stall, session: u64) {
        if let Some(stall) = self.stall.get() {
            stall(at, session);
        }
    }

    /// The kind the current session was lost with, or `None` while it is
    /// not lost.
    pub(crate) fn lost_kind(&self) -> Option<CaptureErrorKind> {
        self.lost.get()
    }

    /// The current session's number: the one the owner thread gives the
    /// next session it builds.
    pub(crate) fn current_session(&self) -> u64 {
        self.lost.current()
    }

    /// The reset of a reopen, under the publisher's lock: the session
    /// number advances, `arrived` is cleared, `capture(Timeout)` goes in
    /// every mailbox (which starts a new capture generation), and the
    /// counts are read, so an old session's error posted before is counted
    /// before the baseline. Returns `(published, failed)`.
    pub(crate) fn advance(&self, counts: &Counts) -> (u64, u64) {
        let mut publisher = lock(&self.publisher);
        self.lost.advance();
        self.arrived.store(false, Release);
        if let Some(publisher) = publisher.as_mut() {
            publisher.fail(StageError::capture(CaptureErrorKind::Timeout));
        }
        counts.now()
    }

    /// Puts `error` in every mailbox while the publisher is in place.
    pub(crate) fn fail(&self, error: StageError) {
        if let Some(publisher) = lock(&self.publisher).as_mut() {
            publisher.fail(error);
        }
    }

    /// The configuration a session was built with: its layout is what
    /// samples are read by from now on (before the first request), and the
    /// diagnostics report it.
    pub(crate) fn set_configured(&self, configured: Configured) {
        self.set_layout(configured.layout);
        self.scaled.store(configured.scaled, SeqCst);
        *lock(&self.configured) = Some(configured);
    }

    /// The configuration of the current session, or of the last one built
    /// when a reopen's build failed; `None` before the first. A copy, made
    /// under its own lock.
    pub(crate) fn configured(&self) -> Option<Configured> {
        *lock(&self.configured)
    }

    /// The layout samples are read by from now on.
    pub(crate) fn set_layout(&self, layout: SampleLayout) {
        *lock(&self.layout) = layout;
    }

    /// The layout samples are read by, for the diagnostics: `None` until a
    /// sample of the current session reached `publish` with the publisher
    /// in place; then the layout that sample was read by and, after a type
    /// change of an unscaled session, the new type from that change on,
    /// whether or not a sample of it has arrived yet (a scaled session ends
    /// at a type change, so its layout never follows one). The layout's
    /// lock is taken for a copy and released here, so it never nests in
    /// another.
    ///
    /// Without scaling this backend reads every sample by the reader's
    /// current type, which `follow_type_change` re-reads on the
    /// type-changed flags. Microsoft documents
    /// `MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED` (`MF_SOURCE_READER_FLAG`,
    /// <https://learn.microsoft.com/en-us/windows/win32/api/mfreadwrite/ne-mfreadwrite-mf_source_reader_flag>)
    /// as "The current media has type changed for one or more streams. To
    /// get the current media type, call the
    /// IMFSourceReader::GetCurrentMediaType method."
    ///
    /// The `Release` store in `publish` and the `Acquire` load here pair,
    /// as for `pending`: once the flag is seen, so is the layout written
    /// before that sample was published.
    pub(crate) fn last_layout(&self) -> Option<SampleLayout> {
        if !self.arrived.load(Acquire) {
            return None;
        }
        let layout = *lock(&self.layout);
        Some(layout)
    }

    /// Pictures the publisher dropped because every pool slot was held; 0
    /// once closed.
    pub(crate) fn pool_drops(&self) -> u64 {
        lock(&self.publisher)
            .as_ref()
            .map_or(0, Publisher::dropped_frames)
    }

    /// Fills the reader slot with `session`'s reader (before its first
    /// request).
    pub(crate) fn put_reader(&self, session: u64, requester: Requester) {
        *lock(&self.reader) = Some((session, requester));
    }

    /// Takes the reader out of its slot, under the lock every request is
    /// made under, so no request follows the take. It stops nothing: every
    /// caller stops the reader's session first (`stop_session`,
    /// `release_built`), since a taken reader's callbacks of a session not
    /// stopped could still publish.
    pub(crate) fn take_reader(&self) -> Option<Requester> {
        lock(&self.reader).take().map(|(_, requester)| requester)
    }

    /// Takes the publisher; dropping it closes every receiver.
    pub(crate) fn take_publisher(&self) -> Option<Publisher> {
        lock(&self.publisher).take()
    }

    /// Whether the publisher is still in place (not yet closed).
    #[cfg(test)]
    pub(crate) fn has_publisher(&self) -> bool {
        lock(&self.publisher).is_some()
    }

    /// `session`'s stream is over: it is stopped so no later callback of it
    /// publishes or requests; `kind` is stored for it unless a kind is
    /// stored already; and, while it is still the current session, the
    /// stored kind, which the timeout hook also reports, goes to every
    /// receiver. An old session fails nothing.
    fn lose(&self, session: &Session, kind: CaptureErrorKind) {
        session.stop();
        let stored = self.lost.set(session.number(), kind);
        #[cfg(test)]
        self.stall_at(Stall::Publishing, session.number());
        let mut publisher = lock(&self.publisher);
        if self.lost.current() != session.number() {
            return;
        }
        if let Some(publisher) = publisher.as_mut() {
            publisher.fail(StageError::capture(stored));
        }
    }

    /// Publishes the picture in `sample`, which arrived at `time`, while
    /// `session` is current; a sample that cannot be read is counted and
    /// skipped, never published. Under scaling the buffer's own pitch is
    /// required (`with_picture`), and `FirstUnreadable` says the session's
    /// first sample could not be read. The publisher's lock is released on
    /// return.
    fn publish(&self, session: &Session, sample: &IMFSample, time: CaptureTime) -> Published {
        let layout = *lock(&self.layout);
        let scaled = self.scaled.load(SeqCst);
        #[cfg(test)]
        self.stall_at(Stall::Publishing, session.number());
        let mut publisher = lock(&self.publisher);
        if self.lost.current() != session.number() {
            return Published::Done;
        }
        let Some(publisher) = publisher.as_mut() else {
            return Published::Done;
        };
        // Before the read: a sample the frame path refuses still arrived.
        self.arrived.store(true, Release);
        let read = with_picture(self.ready, sample, layout, scaled, |picture| {
            #[cfg(test)]
            test_seams::panic_if_planted();
            publisher.publish(picture, time);
        });
        if read.is_ok() {
            session.read_one.store(true, SeqCst);
            return Published::Done;
        }
        self.skipped.fetch_add(1, Relaxed);
        if scaled && !session.read_one.load(SeqCst) {
            Published::FirstUnreadable
        } else {
            Published::Done
        }
    }

    /// After a type change (`flags`, the reader's flag bits): without
    /// scaling, reads the current type again and samples are read by it.
    /// False when the callback must stop: the slot holds no reader of
    /// `session` (taken by a close, or replaced by a reopen: that session
    /// is already being stopped, so it leaves quietly), the type cannot be
    /// read (lost as `Other`), or the session is scaled.
    ///
    /// A scaled session is lost as `FormatNotOffered` before the new type
    /// is read. The reader's video processor was asked for one conversion
    /// and checked once, at open; a changed type means a camera mode or a
    /// chain that was not checked. A native change would leave the state
    /// seen at set-up on a Logitech C922 (Windows 11 build 26300, ARM64):
    /// with the native type set as a current type before the scaled type,
    /// the reader ran the camera at another mode and delivered the asked
    /// size with the picture pillarboxed. And a processor the reader
    /// inserts anew converts the frame rate again by default
    /// (`MF_XVP_DISABLE_FRC`), so one capture would count as several
    /// (ADR-0017). No such change was observed mid-stream on that camera;
    /// the session ends rather than carry on unchecked. Other Source
    /// Reader users carry on at these flags
    /// (OpenCV's `modules/videoio/src/cap_msmf.cpp` logs them), and none of
    /// them scales through the reader.
    fn follow_type_change(&self, session: &Session, flags: u32) -> bool {
        let slot = lock(&self.reader);
        let Some((_, requester)) = slot.as_ref().filter(|(n, _)| *n == session.number()) else {
            return false;
        };
        if self.scaled.load(SeqCst) {
            drop(slot);
            self.note_scaled_type_change(session, flags);
            self.lose(session, CaptureErrorKind::FormatNotOffered);
            return false;
        }
        let current = requester.current_layout(self.ready);
        drop(slot);
        let Some(layout) = current else {
            self.lose(session, CaptureErrorKind::Other);
            return false;
        };
        *lock(&self.layout) = layout;
        true
    }

    /// One event for a scaled session's type change (it ends the session):
    /// the reader's flag bits, and `none_read`: no sample of this session
    /// had been read before this callback (also true when the callback
    /// carries only a stream tick or no sample). No picture data. The
    /// `lose` that follows stops the session, so this fires at most once
    /// per session.
    fn note_scaled_type_change(&self, session: &Session, flags: u32) {
        tracing::warn!(
            flags,
            none_read = !session.read_one.load(SeqCst),
            "the camera's type changed under a scaled session; the session ends"
        );
    }

    /// Requests `session`'s next sample while holding the slot's lock,
    /// which the reader is taken under, so no request follows the take.
    /// Nothing is requested once the camera's drop has begun, once the
    /// session is stopped, or when the slot holds another session's reader.
    /// True when a request was made; a failed request ends the session.
    pub(crate) fn request_next(&self, session: &Session) -> bool {
        let slot = lock(&self.reader);
        if self.closed.load(SeqCst) || session.stopped() {
            return false;
        }
        let Some((_, requester)) = slot.as_ref().filter(|(n, _)| *n == session.number()) else {
            return false;
        };
        // Set before the call: the callback may come on another thread
        // before `ReadSample` returns, and it clears the flag.
        session.pending.store(true, Release);
        let requested = requester.request();
        if requested.is_err() {
            session.pending.store(false, Release);
        }
        drop(slot);
        if requested.is_err() {
            self.lose(session, CaptureErrorKind::Other);
        }
        requested.is_ok()
    }
}

/// What `publish` tells its caller.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Published {
    /// Published, skipped, or not this session's to publish.
    Done,
    /// The first sample of a scaled session could not be read.
    FirstUnreadable,
}

/// How often the timeout hook may ask whether the device is still listed,
/// across all receivers (as the macOS backend's hook limits its query).
pub(crate) const ASK_INTERVAL_MS: u64 = 1000;

/// The timeout hook's answer for a silent receiver: `NotFound` once the
/// owner thread found the device no longer listed, the kind stored for the
/// current session once it is lost, else a plain timeout. Every call first
/// marks the stream as not delivering (`counts`, filled once the hand-off
/// exists), as the macOS backend's hook does, so a reopen asked after a
/// silence acts. Until the device is found missing it calls `ask` at most
/// once a second, a lost stream included (an unplug ends the stream before
/// it is found missing), and `ask` must only post a request to the owner
/// thread, since it runs on a consumer thread. Never blocks, never calls
/// Media Foundation, never fails a receiver itself.
pub(crate) fn timeout_hook(
    lost: Arc<Lost>,
    listed: Arc<AtomicBool>,
    counts: Arc<OnceLock<Counts>>,
    ask: Box<dyn Fn() + Send + Sync>,
) -> TimeoutHook {
    let last_ask = AtomicU64::new(0);
    Arc::new(move || {
        if let Some(counts) = counts.get() {
            counts.mark_not_delivering();
        }
        if !listed.load(SeqCst) {
            return Some(StageError::capture(CaptureErrorKind::NotFound));
        }
        let now = u64::try_from(capture_now().as_duration().as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        let last = last_ask.load(Relaxed);
        let due = last == 0 || now.saturating_sub(last) >= ASK_INTERVAL_MS;
        if due
            && last_ask
                .compare_exchange(last, now, Relaxed, Relaxed)
                .is_ok()
        {
            ask();
        }
        lost.get().map(StageError::capture)
    })
}

thread_local! {
    /// Whether this thread is inside `on_read_sample`. `const`, with no
    /// destructor, so it is safe on Media Foundation's threads.
    static INSIDE: Cell<bool> = const { Cell::new(false) };
}

/// Counts the call out of its session's `running` and clears `INSIDE` when
/// dropped, on return and on unwind alike.
struct Leave<'a>(&'a Session);

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.0.leave();
        INSIDE.with(|inside| inside.set(false));
    }
}

/// Runs `work`; a panic ends `session` as `Other` (unless a kind is stored
/// for it already) and, while it is current, fails every receiver. The
/// callback is called from Media Foundation's frames, which an unwind must
/// never cross (as the macOS delegate's `guarded`).
fn guarded(shared: &Shared, session: &Session, work: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        shared.lose(session, CaptureErrorKind::Other);
    }
}

fn has(flags: u32, flag: MF_SOURCE_READER_FLAG) -> bool {
    flags & flag.0.cast_unsigned() != 0
}

/// `OnReadSample`'s body: errors end the session, a type change is
/// followed (or, under scaling, ends the session), a sample is published,
/// and the next one requested.
fn on_read_sample(
    shared: &Shared,
    session: &Session,
    status: HRESULT,
    flags: u32,
    sample: Option<&IMFSample>,
) {
    guarded(shared, session, || {
        if INSIDE.with(|inside| inside.replace(true)) {
            // Entered again under our own request: touch no lock.
            shared.re_entered.fetch_add(1, Relaxed);
            session.stop();
            shared.lost.set(session.number(), kind_of_status(status));
            // It answers the request just made, which is then not pending.
            session.pending.store(false, Release);
            return;
        }
        #[cfg(test)]
        shared.stall_at(Stall::Entered, session.number());
        session.running.fetch_add(1, SeqCst);
        let _leave = Leave(session);
        // This call answers the one outstanding request.
        session.pending.store(false, Release);
        read_sample(shared, session, status, flags, sample);
    });
}

/// One callback's work for its session. Under scaling, a first sample the
/// frame path cannot read ends the session as `FormatNotOffered`: it catches
/// a video processor that does not deliver what was read back from it (no
/// 2D buffer, a short buffer, another buffer count), not a device that
/// ignored its mode, since the processor fits whatever arrives into the
/// size asked. Later unreadable samples are counted and skipped.
fn read_sample(
    shared: &Shared,
    session: &Session,
    status: HRESULT,
    flags: u32,
    sample: Option<&IMFSample>,
) {
    #[cfg(test)]
    shared.stall_at(Stall::Counted, session.number());
    if session.stopped() {
        return;
    }
    if status.is_err() {
        shared.lose(session, kind_of_status(status));
        return;
    }
    if has(flags, MF_SOURCE_READERF_ERROR) || has(flags, MF_SOURCE_READERF_ENDOFSTREAM) {
        shared.lose(session, CaptureErrorKind::Other);
        return;
    }
    let changed = has(flags, MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED)
        || has(flags, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    if changed && !shared.follow_type_change(session, flags) {
        return;
    }
    if let Some(sample) = sample.filter(|_| !has(flags, MF_SOURCE_READERF_STREAMTICK)) {
        // Stamped on arrival (ADR-0017).
        if shared.publish(session, sample, capture_now()) == Published::FirstUnreadable {
            shared.lose(session, CaptureErrorKind::FormatNotOffered);
            return;
        }
    }
    shared.request_next(session);
}

/// The callback object one reader is given
/// (`MF_SOURCE_READER_ASYNC_CALLBACK`): a thin forwarder to the functions
/// above for its own session, each of which runs inside `catch_unwind`, so
/// no unwind crosses Media Foundation's frames. Every method returns
/// `S_OK`, as Microsoft's and Qt's callbacks do. The owner thread makes it
/// with the session's cells; the fields are reachable so the tests'
/// scripted builder can hand this plain value (which is `Send`, unlike the
/// COM interface) to the thread that delivers.
#[implement(IMFSourceReaderCallback)]
pub(crate) struct Callback {
    pub(crate) shared: Arc<Shared>,
    pub(crate) session: Arc<Session>,
}

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream: u32,
        flags: u32,
        _timestamp: i64,
        sample: Ref<IMFSample>,
    ) -> ::windows::core::Result<()> {
        on_read_sample(&self.shared, &self.session, status, flags, sample.as_ref());
        Ok(())
    }

    /// Marks the session flushed and wakes the drain.
    fn OnFlush(&self, _stream: u32) -> ::windows::core::Result<()> {
        guarded(&self.shared, &self.session, || self.session.note_flushed());
        Ok(())
    }

    /// Nothing to do: an event carries no frame.
    /// Guarded all the same, so every method keeps the same boundary.
    fn OnEvent(&self, _stream: u32, _event: Ref<IMFMediaEvent>) -> ::windows::core::Result<()> {
        guarded(&self.shared, &self.session, || {});
        Ok(())
    }
}

/// What tests reach into the callback with. Thread-local, so tests on
/// other threads of `cargo test` do not see each other.
#[cfg(test)]
pub(crate) mod test_seams {
    use std::cell::Cell;

    thread_local! {
        /// Makes the next publish on this thread panic, with the
        /// publisher's lock held.
        pub(crate) static PANIC: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn panic_if_planted() {
        if PANIC.with(|panic| panic.replace(false)) {
            panic!("planted in the publish path");
        }
    }
}
