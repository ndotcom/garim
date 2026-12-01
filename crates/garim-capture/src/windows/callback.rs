// SPDX-License-Identifier: GPL-3.0-or-later
//! The Source Reader's callback in asynchronous mode: what Media
//! Foundation's work-queue threads run for each sample, and the state they
//! share with the owner thread and the timeout hook.
//!
//! Invariants:
//! - the next sample is requested only while the reader slot's lock is
//!   held, and close sets `closing` and takes the reader under that same
//!   lock, so no request is made after the take;
//! - a callback entered again on a thread already inside one never takes a
//!   lock: it sets `closing` and stores why the stream is `lost`, and the
//!   stream ends through the timeout hook instead of deadlocking;
//! - every callback body runs inside `catch_unwind`: a panic publishes
//!   nothing, sets `closing`, stores `Other` as `lost` (unless a kind is
//!   stored already), fails the receivers and returns;
//! - every error that ends the stream (`lose`) sets `closing` as well, so
//!   no later callback publishes or requests;
//! - the first kind stored in `lost` stays, and the receivers and the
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
use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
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

/// Why the stream is lost, or that it is not: one cell shared by the
/// callback, the owner thread and the timeout hook, which exists before the
/// publisher does.
///
/// The first kind stored stays: the first error is the cause, and the
/// errors after it are its consequences. Go's `errgroup` `Group.Wait`
/// likewise "returns the first non-nil error (if any) from them"
/// (<https://pkg.go.dev/golang.org/x/sync/errgroup>), and Java's
/// `CompletableFuture.completeExceptionally` acts only "If not already
/// completed"
/// (<https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/util/concurrent/CompletableFuture.html>).
/// The receivers' mailbox (`handoff.rs`) is newest-wins instead; the two
/// agree because `lose` sends the kind stored here, not the one it was
/// given.
///
/// `OnceLock::get` "never blocks" (std's documentation), which the hook,
/// on a consumer thread, needs. `set` "May block if another thread is
/// currently attempting to initialize the cell", and that thread is only
/// ever storing a kind here: it calls out to nothing and holds the cell for
/// that store alone, so the re-entered callback, which must take none of
/// Garim's locks, may use it.
#[derive(Default)]
pub(crate) struct Lost(OnceLock<CaptureErrorKind>);

impl Lost {
    /// Stores `kind` if nothing was lost yet, and returns the kind that is
    /// stored: `kind`, or the one stored before it.
    pub(crate) fn set(&self, kind: CaptureErrorKind) -> CaptureErrorKind {
        let _ = self.0.set(kind);
        self.0.get().copied().unwrap_or(kind)
    }

    /// The kind stored, or `None` while the stream is not lost.
    pub(crate) fn get(&self) -> Option<CaptureErrorKind> {
        self.0.get().copied()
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
// enters `Shared`'s slot; while it is there every call to it is made under
// the slot's mutex; once taken out only the owner thread holds it.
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

/// What the callback's threads, the owner thread and the timeout hook
/// share. Counters are `Relaxed`: read for diagnostics only.
pub(crate) struct Shared {
    ready: Ready,
    /// `None` once closed; a late callback publishes nothing.
    publisher: Mutex<Option<Publisher>>,
    /// `None` before open and from close on; empty means closing.
    pub(crate) reader: Mutex<Option<Requester>>,
    /// How samples of the current type are read.
    layout: Mutex<SampleLayout>,
    /// Set by close (under the reader lock) or by a re-entered callback.
    pub(crate) closing: AtomicBool,
    /// A sample reached `publish` while the publisher was in place (set
    /// before the sample is read, so a refused sample counts; a callback
    /// after the publisher was taken does not). That last case is only a
    /// race inside close: after a real close `closing` stops the callback
    /// before `publish`, and no camera is left to ask the diagnostics of.
    /// A refused sample counts because `Diagnostics::last_buffer_code`
    /// names "the last buffer that arrived", as the other two backends
    /// record it, before the buffer is checked: `macos/delegate.rs`
    /// `on_pixel_buffer` stores the code (`note_code`) and the matrix
    /// before the buffer is locked, and `linux/stream.rs` `dequeue` sets
    /// `seen` once a dequeued buffer's index is known, before the picture
    /// is read or refused.
    arrived: AtomicBool,
    /// Why the stream ended, once it has; shared with the timeout hook.
    lost: Arc<Lost>,
    /// Set by `OnFlush`; close waits on it.
    flushed: Mutex<bool>,
    flush_done: Condvar,
    /// Samples the frame path could not read.
    pub(crate) skipped: AtomicU64,
    /// Callbacks entered on a thread already inside one.
    pub(crate) re_entered: AtomicU64,
    /// A `ReadSample` was made whose `OnReadSample` has not come yet.
    pending: AtomicBool,
    /// `OnReadSample` calls running now, on any thread.
    in_callback: AtomicUsize,
    /// Run at the start of every callback's work (tests stall it there).
    #[cfg(test)]
    pub(crate) on_callback: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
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
    ) -> Shared {
        Shared {
            ready,
            publisher: Mutex::new(Some(publisher)),
            reader: Mutex::new(None),
            layout: Mutex::new(layout),
            closing: AtomicBool::new(false),
            arrived: AtomicBool::new(false),
            lost,
            flushed: Mutex::new(false),
            flush_done: Condvar::new(),
            skipped: AtomicU64::new(0),
            re_entered: AtomicU64::new(0),
            pending: AtomicBool::new(false),
            in_callback: AtomicUsize::new(0),
            #[cfg(test)]
            on_callback: Mutex::new(None),
        }
    }

    /// The layout samples are read by from now on (open, after the read-back
    /// and before the first request).
    pub(crate) fn set_layout(&self, layout: SampleLayout) {
        *lock(&self.layout) = layout;
    }

    /// The layout samples are read by, for the diagnostics: `None` until a
    /// sample reached `publish` with the publisher in place; then the
    /// layout that sample was read by and, after a type change, the new
    /// type from that change on, whether or not a sample of it has arrived
    /// yet. The layout's lock is taken for a copy and released here, so it
    /// never nests in another.
    ///
    /// This backend reads every sample by the reader's current type, which
    /// `follow_type_change` re-reads on the type-changed flags. Microsoft
    /// documents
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

    /// Waits up to `bound` for `OnFlush`; whether it came.
    pub(crate) fn wait_flushed(&self, bound: Duration) -> bool {
        let flushed = lock(&self.flushed);
        let (flushed, _) = self
            .flush_done
            .wait_timeout_while(flushed, bound, |flushed| !*flushed)
            .unwrap_or_else(PoisonError::into_inner);
        *flushed
    }

    /// Whether a `ReadSample` is outstanding (no `OnReadSample` for it yet).
    pub(crate) fn pending(&self) -> bool {
        self.pending.load(Acquire)
    }

    /// How many `OnReadSample` calls are running now.
    pub(crate) fn in_callback(&self) -> usize {
        self.in_callback.load(Acquire)
    }

    /// Fills the reader slot (open, before the first request).
    pub(crate) fn put_reader(&self, requester: Requester) {
        *lock(&self.reader) = Some(requester);
    }

    /// Close's first step: sets `closing` and takes the reader under the
    /// slot's lock, so no callback requests a sample after this returns.
    pub(crate) fn take_reader(&self) -> Option<Requester> {
        let mut slot = lock(&self.reader);
        self.closing.store(true, Release);
        slot.take()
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

    /// Whether `OnFlush` has come.
    #[cfg(test)]
    pub(crate) fn flushed(&self) -> bool {
        *lock(&self.flushed)
    }

    /// The stream is over: `closing` so no later callback publishes or
    /// requests; `kind` stored in `lost` unless a kind is stored already;
    /// and the stored kind, which the timeout hook also reports, for every
    /// receiver.
    fn lose(&self, kind: CaptureErrorKind) {
        self.closing.store(true, Release);
        let stored = self.lost.set(kind);
        if let Some(publisher) = lock(&self.publisher).as_mut() {
            publisher.fail(StageError::capture(stored));
        }
    }

    /// Publishes the picture in `sample`, which arrived at `time`; a sample
    /// that cannot be read is counted and skipped, never published.
    fn publish(&self, sample: &IMFSample, time: CaptureTime) {
        let layout = *lock(&self.layout);
        let mut publisher = lock(&self.publisher);
        let Some(publisher) = publisher.as_mut() else {
            return;
        };
        // Before the read: a sample the frame path refuses still arrived.
        self.arrived.store(true, Release);
        let read = with_picture(self.ready, sample, layout, |picture| {
            #[cfg(test)]
            test_seams::panic_if_planted();
            publisher.publish(picture, time);
        });
        if read.is_err() {
            self.skipped.fetch_add(1, Relaxed);
        }
    }

    /// Reads the current type again after a type change. False when the
    /// callback must stop: the slot is empty (closing) or the type cannot
    /// be read (lost).
    fn follow_type_change(&self) -> bool {
        let slot = lock(&self.reader);
        let Some(requester) = slot.as_ref() else {
            return false;
        };
        let current = requester.current_layout(self.ready);
        drop(slot);
        let Some(layout) = current else {
            self.lose(CaptureErrorKind::Other);
            return false;
        };
        *lock(&self.layout) = layout;
        true
    }

    /// Requests the next sample while holding the slot's lock, which close
    /// takes the reader under, so no request follows the take. True
    /// when a request was made; a failed request ends the stream.
    pub(crate) fn request_next(&self) -> bool {
        let slot = lock(&self.reader);
        if self.closing.load(Acquire) {
            return false;
        }
        let Some(requester) = slot.as_ref() else {
            return false;
        };
        // Set before the call: the callback may come on another thread
        // before `ReadSample` returns, and it clears the flag.
        self.pending.store(true, Release);
        let requested = requester.request();
        if requested.is_err() {
            self.pending.store(false, Release);
        }
        drop(slot);
        if requested.is_err() {
            self.lose(CaptureErrorKind::Other);
        }
        requested.is_ok()
    }
}

/// How often the timeout hook may ask whether the device is still listed,
/// across all receivers (as the macOS backend's hook limits its query).
const ASK_INTERVAL_MS: u64 = 1000;

/// The timeout hook's answer for a silent receiver: `NotFound` once the
/// owner thread found the device no longer listed, the kind stored in
/// `lost` once the stream is lost, else a plain timeout. Until the device
/// is found missing it calls `ask` at most once a second, a lost stream
/// included (an unplug ends the stream before it is found missing), and
/// `ask` must only post a request to the owner thread, since it runs on a
/// consumer thread. Never blocks, never calls Media Foundation.
pub(crate) fn timeout_hook(
    lost: Arc<Lost>,
    listed: Arc<AtomicBool>,
    ask: Box<dyn Fn() + Send + Sync>,
) -> TimeoutHook {
    let last_ask = AtomicU64::new(0);
    Arc::new(move || {
        if !listed.load(Acquire) {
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

/// Clears `INSIDE` when dropped, on return and on unwind alike.
/// Also counts the call out of `in_callback`.
struct Leave<'a>(&'a Shared);

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        self.0.in_callback.fetch_sub(1, Release);
        INSIDE.with(|inside| inside.set(false));
    }
}

/// Runs `work`; a panic ends the stream as `Other` (unless a kind is
/// stored already) and fails every receiver. The callback
/// is called from Media Foundation's frames, which an unwind must never
/// cross (as the macOS delegate's `guarded`).
fn guarded(shared: &Shared, work: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(work)).is_err() {
        shared.lose(CaptureErrorKind::Other);
    }
}

fn has(flags: u32, flag: MF_SOURCE_READER_FLAG) -> bool {
    flags & flag.0.cast_unsigned() != 0
}

/// `OnReadSample`'s body: errors end the stream, a type change is
/// followed, a sample is published, and the next one requested.
fn on_read_sample(shared: &Shared, status: HRESULT, flags: u32, sample: Option<&IMFSample>) {
    guarded(shared, || {
        if INSIDE.with(|inside| inside.replace(true)) {
            // Entered again under our own request: touch no lock.
            shared.re_entered.fetch_add(1, Relaxed);
            shared.closing.store(true, Release);
            // Not one of Garim's locks: `Lost`'s cell is held only for a
            // store and calls out to nothing (see `Lost`).
            shared.lost.set(kind_of_status(status));
            // It answers the request just made, which is then not pending.
            shared.pending.store(false, Release);
            return;
        }
        shared.in_callback.fetch_add(1, Release);
        let _leave = Leave(shared);
        // This call answers the one outstanding request.
        shared.pending.store(false, Release);
        read_sample(shared, status, flags, sample);
    });
}

fn read_sample(shared: &Shared, status: HRESULT, flags: u32, sample: Option<&IMFSample>) {
    #[cfg(test)]
    if let Some(on_callback) = lock(&shared.on_callback).as_ref() {
        on_callback();
    }
    if shared.closing.load(Acquire) {
        return;
    }
    if status.is_err() {
        shared.lose(kind_of_status(status));
        return;
    }
    if has(flags, MF_SOURCE_READERF_ERROR) || has(flags, MF_SOURCE_READERF_ENDOFSTREAM) {
        shared.lose(CaptureErrorKind::Other);
        return;
    }
    let changed = has(flags, MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED)
        || has(flags, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED);
    if changed && !shared.follow_type_change() {
        return;
    }
    if let Some(sample) = sample.filter(|_| !has(flags, MF_SOURCE_READERF_STREAMTICK)) {
        // Stamped on arrival (ADR-0017).
        shared.publish(sample, capture_now());
    }
    shared.request_next();
}

/// `OnFlush`'s body: marks the reader flushed and wakes close.
fn on_flush(shared: &Shared) {
    guarded(shared, || {
        *lock(&shared.flushed) = true;
        shared.flush_done.notify_all();
    });
}

/// The callback object the Source Reader is given
/// (`MF_SOURCE_READER_ASYNC_CALLBACK`): a thin forwarder to the
/// functions above, each of which runs inside `catch_unwind`, so no unwind
/// crosses Media Foundation's frames. Every method returns `S_OK`, as
/// Microsoft's and Qt's callbacks do.
#[implement(IMFSourceReaderCallback)]
pub(crate) struct Callback(pub(crate) Arc<Shared>);

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _stream: u32,
        flags: u32,
        _timestamp: i64,
        sample: Ref<IMFSample>,
    ) -> ::windows::core::Result<()> {
        on_read_sample(&self.0, status, flags, sample.as_ref());
        Ok(())
    }

    fn OnFlush(&self, _stream: u32) -> ::windows::core::Result<()> {
        on_flush(&self.0);
        Ok(())
    }

    /// Nothing to do: an event carries no frame.
    /// Guarded all the same, so every method keeps the same boundary.
    fn OnEvent(&self, _stream: u32, _event: Ref<IMFMediaEvent>) -> ::windows::core::Result<()> {
        guarded(&self.0, || {});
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
