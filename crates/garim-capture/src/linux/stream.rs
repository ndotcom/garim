// SPDX-License-Identifier: GPL-3.0-or-later
//! Open, the capture thread and teardown of a V4L2 camera, in YUYV or
//! Motion-JPEG (decoded to BGRA by `mjpeg.rs`).
//!
//! [`start`] takes the process's one-camera guard, allocates the pool and
//! the wake pipe, and spawns the capture thread, which does the whole open
//! sequence: on a UVC camera `open`, `S_FMT` and `STREAMON` talk to the
//! device over USB and can take seconds, and Chromium likewise posts the
//! V4L2 open to its capture thread (`video_capture_device_linux.cc` L61,
//! L84-86). The caller waits at most [`Bounds::open`] (10 s, the Windows
//! backend's bound) for the answer; a thread that answers later tears down
//! what it built, and once the caller has given up the open stops at its
//! next step. A thread stuck in an ioctl that never returns keeps the
//! guard, so every later open in this process is `Busy` until restart.
//! The wake pipe is made on the caller's thread before the device is
//! opened, not after the buffers are queued: the caller must be able to
//! wake a thread that is still opening (an open that timed out, a drop).
//!
//! The loop `poll`s the device and the wake pipe for at most 1 s
//! (Chromium's `v4l2_capture_delegate.cc` polls 1000 ms; libwebrtc's
//! `video_capture_v4l2.cc` selects 1 s); it dequeues only
//! after `POLLIN`, checks every value the driver hands back (the index,
//! the error flag, `bytesused` against the mapping, the length against
//! `stride × height` for YUYV, the whole decode at the granted size for
//! Motion-JPEG), publishes, and only then requeues the buffer (the
//! publisher copies). A frame that fails a check is skipped and counted,
//! however many fail in a row: one bad frame must not end the session
//! (OBS stops capturing after one decode failure; Garim does not), and a
//! camera whose every frame fails reaches the receivers as their timeout,
//! which the pipeline turns into the neutral frame. Any `DQBUF` error
//! ends the stream at once, as Chromium treats it
//! (`v4l2_capture_delegate.cc` L1110-1113): `ENODEV` as `NotFound`, the
//! rest as `Other`.
//! After the stream ends the thread tears the device down at once (so the
//! camera is released and its light goes off) and parks on the wake pipe,
//! keeping the publisher, so the receivers' timeout hook keeps reporting
//! the error.
//!
//! The wake pipe carries two things: the camera's drop (the `closing`
//! flag, then a byte and the write end closed) and a reopen request (the
//! cause in `pending`, then a byte; ADR-0013). After a wake the thread
//! drains the pipe and then reads the flags, so a flag set after the drain
//! leaves its byte for the next turn; OBS's udev thread wakes the same way,
//! a flag looked at after a wake on an eventfd in its `poll`
//! (`plugins/linux-v4l2/v4l2-udev.c` L122, L160, L187 at obs-studio
//! 6b65810), though it wakes only once, to exit. A request is read only
//! after a wake, so the frame path is unchanged; a stream that is woken
//! stays open, and a request that does not act costs one turn. A reopen
//! that acts runs on this thread, which keeps the one-camera guard and
//! the publisher: the device is torn down, `capture(Timeout)` goes into
//! every mailbox, and the device is opened again by the one open path,
//! which gives up between its steps once the camera is closing. Which
//! camera is opened is `reopen_device`'s. Every failure of a reopen is an
//! ended stream, its error through the receivers.
//!
//! Teardown is the drop of values the thread owns, in Chromium's order
//! (`v4l2_capture_delegate.cc` L1203-1218): the publisher (closing every mailbox), then `STREAMOFF`, the
//! unmapping, `REQBUFS(0)` and `close` of the device, then the closing
//! flag (and the wake pipe's write end, if the camera's drop has not taken
//! it), the read end, then the guard, and last the "closed" answer the
//! camera's drop waits at most [`Bounds::close`] for (ADR-0008) before
//! detaching. A panic anywhere on the thread drops the same values in the
//! same order.
//!
//! `V4L2_EVENT_SOURCE_CHANGE` is not subscribed to: a resolution change
//! reaches the loop as frames whose length no longer fits, which are
//! skipped and counted.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, Stage, StageError};

use super::calls::{Calls, Errno, Fd, Mapping, Ready, WakeRead, WakeWrite};
use super::choose::{Chosen, choose_mode};
use super::mjpeg::Decoder;
use super::nodes::{Identity, OpenNode, list_cameras, open_camera, video_nodes};
use super::sys::{
    BUF_FLAG_ERROR, BUF_TYPE_VIDEO_CAPTURE, Buffer, CAP_TIMEPERFRAME, COLORSPACE_BT2020,
    COLORSPACE_DCI_P3, COLORSPACE_JPEG, COLORSPACE_REC709, COLORSPACE_SMPTE240M, FIELD_ANY, Format,
    Fract, MEMORY_MMAP, PIX_FMT_MJPEG, PixFormat, QUANTIZATION_DEFAULT, QUANTIZATION_FULL_RANGE,
    RequestBuffers, StreamParm, VIDEO_MAX_FRAME, YCBCR_ENC_601, YCBCR_ENC_709, YCBCR_ENC_BT2020,
    YCBCR_ENC_DEFAULT, YCBCR_ENC_SMPTE240M, YCBCR_ENC_XV601, YCBCR_ENC_XV709, Zeroed,
};
use crate::capture::{
    ActiveFormat, CaptureRequest, Diagnostics, EndState, Ending, ReopenCause, Reopener, WhenGone,
};
use crate::convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
use crate::ends::{IfItPanicked, WatchedThread};
use crate::handoff::{FrameReceiver, Publisher, TimeoutHook, hand_off};
use crate::open_guard::OpenGuard;

/// How long the loop's `poll` waits before waiting again; only bounds how
/// late a close is seen if the wake pipe failed.
const POLL_TIMEOUT: Duration = Duration::from_secs(1);
/// Buffers asked of the driver (Chromium, libwebrtc and OBS ask for 4).
const BUFFERS: u32 = 4;
/// The fewest buffers streaming works with (OBS fails below 2,
/// `plugins/linux-v4l2/v4l2-helpers.c` L108-120).
const MIN_BUFFERS: u32 = 2;
/// Turns in a row that neither waited nor took a frame (`EAGAIN` from
/// `poll` or from `DQBUF` after `POLLIN`) before the stream ends with
/// `Other`: such a turn returns at once, so without a bound it would spin.
const MAX_IDLE_TURNS: u32 = 10;

/// How long after a reopen's stream started (`STREAMON` returned) "no
/// frame and no error yet" still counts as starting. This is the macOS
/// backend's figure (`macos/reopen.rs`, `WARM_UP`) and must change with
/// it; until a module shared by both backends holds it, each keeps its
/// own copy. Not measured on Linux: the test guests have no camera, so
/// the time from `STREAMON` to a real camera's first frame is a hands-on
/// row. The precedents are the macOS figure's: libwebrtc on Android counts
/// from the session being ready and, after 4000 ms with no frame, reports
/// the camera as frozen without restarting it
/// (`CAMERA_FREEZE_REPORT_TIMOUT_MS`,
/// `sdk/android/api/org/webrtc/CameraVideoCapturer.java` L112 at webrtc
/// db2fab0); Blink's frame monitor waits 100 frame intervals, 3.33 s at
/// 30 fps, for a first frame (`third_party/blink/renderer/modules/
/// mediastream/video_track_adapter.cc` L58 at chromium be84007). Chromium
/// on Linux disagrees: it restarts the stream after one 1000 ms poll
/// timeout and reports an error after ten in a row
/// (`media/capture/video/linux/v4l2_capture_delegate.cc` L67-69 at
/// chromium be84007); 1 s is not taken, since a camera slow to start would
/// be torn down while starting. OBS on Linux waits 5 frame periods, then
/// logs, and restarts only when the user turned that on
/// (`plugins/linux-v4l2/v4l2-input.c` L199-231 at obs-studio 6b65810).
pub(crate) const WARM_UP: Duration = Duration::from_secs(4);

/// The counts a reopen that acted took at its reset, and when its session
/// began.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Acted {
    pub(crate) published: u64,
    pub(crate) failed: u64,
    pub(crate) began: CaptureTime,
}

/// Whether a reopen is under way at `now`: one is `requested` (queued or
/// running, with no bound), or one `acted` and neither count has moved
/// since and the warm-up has not passed. A clock read earlier than
/// `began` counts as inside the warm-up. Pure: nothing clears it, so a
/// paused reader cannot leave it standing.
pub(crate) fn reopening(
    requested: bool,
    acted: Option<Acted>,
    published: u64,
    failed: u64,
    now: CaptureTime,
) -> bool {
    requested
        || acted.is_some_and(|acted| {
            published == acted.published
                && failed == acted.failed
                && now
                    .checked_duration_since(acted.began)
                    .is_none_or(|since| since < WARM_UP)
        })
}

/// A cause's strength when requests are merged: the user's beats a
/// device's, which beats a permission change. 0 is "none".
pub(crate) fn rank(cause: ReopenCause) -> u8 {
    match cause {
        ReopenCause::Permission => 1,
        ReopenCause::Device => 2,
        ReopenCause::User => 3,
    }
}

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

/// The capture kind of `error`; `Other` for an error of another stage,
/// which the backend never makes.
fn kind_of(error: StageError) -> CaptureErrorKind {
    match error.stage {
        Stage::Capture(kind) => kind,
        _ => CaptureErrorKind::Other,
    }
}

/// A lock whose holders only store or copy a whole value, so a poisoned
/// one still holds a whole value.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How long the caller waits for the capture thread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    /// For the open sequence's answer.
    pub(crate) open: Duration,
    /// For the "closed" answer after the camera's drop signals the thread.
    pub(crate) close: Duration,
}

impl Bounds {
    /// 10 s to open (the Windows backend's bound: OpenCV's 10 000 ms per
    /// grab, Chromium's roughly 10 s of retries); 1 s to release
    /// (ADR-0008).
    pub(crate) const REAL: Bounds = Bounds {
        open: Duration::from_secs(10),
        close: Duration::from_secs(1),
    };
}

/// What the capture thread, the camera's owner, the receivers' timeout
/// hook and the reopen handles share. The thread holds `opened` and
/// `acted` only to store a value, never across a system call; `wake` is
/// held across a non-blocking `write` and a `close`.
pub(crate) struct Shared {
    /// 0 while streaming, else the code of the kind the stream ended with.
    ended: AtomicU8,
    /// A buffer the device was given has been dequeued since the last
    /// open.
    seen: AtomicBool,
    pool_drops: AtomicU64,
    /// Frames skipped for `bytesused` zero or beyond the mapping, or
    /// shorter than `stride × height` (YUYV).
    skipped: AtomicU64,
    /// Frames skipped because the driver flagged them as damaged.
    flagged: AtomicU64,
    /// Frames skipped: a Motion-JPEG frame the decoder refuses.
    undecoded: AtomicU64,
    /// The publisher's counters (`handoff.rs`), taken before the
    /// publisher moves to the capture thread.
    published: Arc<AtomicU64>,
    mark: Arc<AtomicU64>,
    failed: Arc<AtomicU64>,
    /// The camera's drop has begun, or the capture thread has gone.
    closing: AtomicBool,
    /// The strongest cause asked and not yet taken ([`rank`]; 0 none).
    pending: AtomicU8,
    /// The wake pipe's write end; `None` once it was taken to be closed.
    wake: Mutex<Option<WakeWrite>>,
    /// What the last successful reopen gave, for the diagnostics; `None`
    /// until one has.
    opened: Mutex<Option<Opened>>,
    /// The reopen that acted and has not been answered.
    acted: Mutex<Option<Acted>>,
}

impl Shared {
    /// The state for a stream whose frames `publisher` hands over, woken
    /// through `wake`.
    pub(crate) fn new(publisher: &Publisher, wake: Option<WakeWrite>) -> Shared {
        Shared {
            ended: AtomicU8::new(0),
            seen: AtomicBool::new(false),
            pool_drops: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            flagged: AtomicU64::new(0),
            undecoded: AtomicU64::new(0),
            published: publisher.published(),
            mark: publisher.mark(),
            failed: publisher.failed(),
            closing: AtomicBool::new(false),
            pending: AtomicU8::new(0),
            wake: Mutex::new(wake),
            opened: Mutex::new(None),
            acted: Mutex::new(None),
        }
    }

    /// Queues a reopen for `cause` and wakes the capture thread: the
    /// stronger of it and the cause already asked stays. Nothing once
    /// closing. The write is made under the end's lock, which the camera's
    /// drop takes the end out under before closing it, so no request ever
    /// writes to a descriptor closed meanwhile. Never blocks: the pipe is
    /// non-blocking and a full pipe already wakes.
    fn ask<C: Calls>(&self, calls: &C, cause: ReopenCause) {
        if self.closing.load(SeqCst) {
            return;
        }
        self.pending.fetch_max(rank(cause), SeqCst);
        if let Some(end) = lock(&self.wake).as_ref()
            && let Err(Errno(errno)) = calls.wake(end)
        {
            tracing::debug!(errno, "waking the capture thread for a reopen failed");
        }
    }

    /// The fact of [`Reopener::reopening`] at `now`. `pending` is read
    /// before the acted half: a pass records that half before `pending`
    /// is cleared. Takes no lock the thread holds across a system call.
    fn under_way(&self, now: CaptureTime) -> bool {
        if self.closing.load(SeqCst) {
            return false;
        }
        self.pending.load(SeqCst) != 0 || self.warming(now)
    }

    /// A reopen acted and the stream has not answered it by `now`, inside
    /// the warm-up ([`reopening`] with nothing requested).
    fn warming(&self, now: CaptureTime) -> bool {
        let acted = *lock(&self.acted);
        let published = self.published.load(SeqCst);
        let failed = self.failed.load(SeqCst);
        reopening(false, acted, published, failed, now)
    }

    /// Whether a request acts at `now`: never once closing, never while
    /// frames arrive (one handed over since the last error, timeout or
    /// reopen), never while a reopen that acted warms up unanswered;
    /// otherwise for every cause. V4L2 has no interruption, and every end
    /// of a stream is an error the publisher counts, which answers a
    /// warm-up.
    fn acts(&self, now: CaptureTime) -> bool {
        let delivering = self.published.load(SeqCst) > self.mark.load(SeqCst);
        !self.closing.load(SeqCst) && !delivering && !self.warming(now)
    }

    /// The receivers' timeout hook: no frame has arrived since this
    /// timeout, then the error the stream ended with, if it ended.
    fn on_timeout(&self) -> Option<StageError> {
        // `fetch_max`, not a store: this runs on a receiver's thread, and
        // a count loaded before the capture thread's `fail` raised the
        // mark must not lower it again, or an ended stream would read as
        // delivering and the next request would do nothing (as the macOS
        // silence check's `mark_at`).
        self.mark.fetch_max(self.published.load(SeqCst), SeqCst);
        self.ended()
    }

    fn end(&self, kind: CaptureErrorKind) {
        let code = if kind == CaptureErrorKind::NotFound {
            1
        } else {
            2
        };
        self.ended.store(code, Relaxed);
    }

    /// The error the stream ended with, for the receivers' timeout hook.
    fn ended(&self) -> Option<StageError> {
        match self.ended.load(Relaxed) {
            0 => None,
            1 => Some(StageError::capture(CaptureErrorKind::NotFound)),
            _ => Some(other()),
        }
    }
}

/// The range and matrix of the granted YUYV format.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Colour {
    pub(crate) range: ColourRange,
    pub(crate) matrix: Option<Matrix>,
}

/// The format the driver granted, checked at open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Granted {
    size: FrameSize,
    /// Bytes from one row's start to the next.
    stride: u32,
    /// `stride × height`: the fewest bytes a frame may have.
    frame_len: u32,
    /// The driver's `sizeimage`, which every buffer must hold.
    sizeimage: u32,
    colour: Colour,
}

/// What the open sequence answers the caller.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Opened {
    active: ActiveFormat,
    colour: Colour,
}

/// The capture thread of an open camera, as its owner holds it. Dropping
/// it signals the thread and waits for its "closed" answer at most
/// [`Bounds::close`], then detaches it.
pub(crate) struct Running<C: Calls + Clone + 'static> {
    calls: C,
    closed: Receiver<()>,
    thread: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    /// What the first open gave; a reopen's is in `shared`.
    opened: Opened,
    close_bound: Duration,
}

impl<C: Calls + Clone + 'static> Running<C> {
    /// The two halves of [`Reopener`] over this camera. Both hold its
    /// state weakly; `ask` only queues and writes one byte, `reopening`
    /// reads atomics, copies a small value and reads the clock.
    pub(crate) fn reopener(&self) -> Reopener {
        let asked = Arc::downgrade(&self.shared);
        let read = Weak::clone(&asked);
        let calls = self.calls.clone();
        let clock = self.calls.clone();
        Reopener {
            ask: Box::new(move |cause| {
                if let Some(shared) = asked.upgrade() {
                    shared.ask(&calls, cause);
                }
            }),
            reopening: Arc::new(move || {
                read.upgrade()
                    .is_some_and(|shared| shared.under_way(clock.now()))
            }),
        }
    }

    /// What the camera has seen. Each skipped frame is counted once, by
    /// the first check it fails: the error flag (`flagged`), then
    /// `bytesused` and YUYV's length (`out_of_bounds`), then the
    /// Motion-JPEG decode (`undecoded`). `late_drops` and `unknown_code`
    /// are always 0 (V4L2 reports neither).
    pub(crate) fn diagnostics(&self) -> Diagnostics {
        let opened = lock(&self.shared.opened).unwrap_or(self.opened);
        let seen = self.shared.seen.load(Relaxed);
        let code = opened.active.code;
        Diagnostics {
            active: opened.active,
            requested_code: code,
            last_buffer_code: seen.then_some(code),
            last_matrix: opened.colour.matrix.filter(|_| seen),
            pool_drops: self.shared.pool_drops.load(Relaxed),
            late_drops: 0,
            unknown_code: 0,
            out_of_bounds: self.shared.skipped.load(Relaxed),
            flagged: self.shared.flagged.load(Relaxed),
            undecoded: self.shared.undecoded.load(Relaxed),
        }
    }
}

impl<C: Calls + Clone + 'static> Running<C> {
    /// Ends the camera without waiting (ADR-0032): the closing flag and
    /// the wake, as the drop gives them, and then the capture thread is
    /// watched instead of waited for. Its finish is the close: the
    /// publisher, the device's teardown and the guard are dropped before
    /// the thread returns, and in the same order when it panics, so a
    /// panic reads as ended too (the thread's panic hook logged it). The
    /// drop that follows finds no thread and repeats only the flag and the
    /// wake, which do nothing the second time.
    pub(crate) fn end(mut self, now: Instant) -> Box<dyn Ending> {
        let thread = self.thread.take();
        stop(
            &self.calls,
            &self.shared,
            &self.closed,
            None,
            self.close_bound,
        );
        match thread {
            Some(thread) => Box::new(WatchedThread::new(thread, now, IfItPanicked::Released)),
            // Not reached: a `Running` keeps its thread until `end` or its
            // drop takes it. A thread nobody watches is not known to have
            // released the device.
            None => Box::new(NotEndedForGood),
        }
    }
}

/// The ending of a camera whose capture thread cannot be watched.
struct NotEndedForGood;

impl Ending for NotEndedForGood {
    fn state(&mut self, _now: Instant) -> EndState {
        EndState::NotEnded
    }
}

impl<C: Calls + Clone + 'static> Drop for Running<C> {
    fn drop(&mut self) {
        let thread = self.thread.take();
        stop(
            &self.calls,
            &self.shared,
            &self.closed,
            thread,
            self.close_bound,
        );
    }
}

/// Ends the camera: from here on a request does nothing and an open in
/// progress gives up at its next step; under the lock a request writes
/// under, the write end is taken out, written to and closed, which makes
/// the read end report hang-up, so the thread is told even when the write
/// fails. Then, when there is a thread, waits at most `bound` for its end
/// and joins it, or detaches it.
fn stop<C: Calls>(
    calls: &C,
    shared: &Shared,
    closed: &Receiver<()>,
    thread: Option<JoinHandle<()>>,
    bound: Duration,
) {
    shared.closing.store(true, SeqCst);
    let mut wake = lock(&shared.wake);
    if let Some(end) = wake.take() {
        if let Err(Errno(errno)) = calls.wake(&end) {
            tracing::debug!(errno, "waking the capture thread failed");
        }
        if let Err(Errno(errno)) = calls.close_wake(end) {
            tracing::debug!(errno, "closing the capture wake pipe failed");
        }
    }
    drop(wake);
    let Some(thread) = thread else {
        return;
    };
    match closed.recv_timeout(bound) {
        Ok(()) | Err(RecvTimeoutError::Disconnected) => {
            // A panic on the thread was already logged by the hook.
            let _ = thread.join();
        }
        Err(RecvTimeoutError::Timeout) => {
            tracing::warn!("the capture thread did not close in time; detached");
        }
    }
}

/// Opens the camera at `node` on a capture thread and starts streaming;
/// a user's reopen that finds no camera at `node` lists the nodes under
/// `root` for the default one. Fails with `Busy` while another camera of
/// this process is open (or a thread still holds one), `FormatNotOffered`
/// when no YUYV or Motion-JPEG mode crops to the output, the device's own
/// error kind for a refused call, and `Other` for buffers that cannot be
/// allocated or when the thread does not answer within `bounds.open`.
pub(crate) fn start<C: Calls + Clone + 'static>(
    calls: C,
    node: PathBuf,
    root: PathBuf,
    request: CaptureRequest,
    bounds: Bounds,
) -> Result<(Running<C>, Vec<FrameReceiver>), StageError> {
    let guard = OpenGuard::acquire()?;
    // The hook needs the state, which needs the publisher's counters: the
    // cell is set once, right after both exist (as the macOS backend's
    // `new_hand_off`).
    let cell: Arc<OnceLock<Weak<Shared>>> = Arc::new(OnceLock::new());
    let hook_cell = Arc::clone(&cell);
    let hook: TimeoutHook = Arc::new(move || hook_cell.get()?.upgrade()?.on_timeout());
    let (publisher, receivers) = hand_off(request.output_size, request.consumers, Some(hook))?;
    let (read, write) = calls.wake_pipe().map_err(|_| other())?;
    let shared = Arc::new(Shared::new(&publisher, Some(write)));
    let _ = cell.set(Arc::downgrade(&shared));
    let read = WakeEnd {
        calls: calls.clone(),
        read,
    };
    let (opened_tx, opened_rx) = sync_channel(1);
    let (closed_tx, closed) = sync_channel(1);
    let thread = Thread {
        calls: calls.clone(),
        node,
        root,
        request,
        publisher,
        wake: read,
        guard,
        opened: opened_tx,
        closed: closed_tx,
        shared: Arc::clone(&shared),
    };
    let spawned = std::thread::Builder::new()
        .name(String::from("garim-capture"))
        .spawn(move || capture_thread(thread));
    let Ok(handle) = spawned else {
        stop(&calls, &shared, &closed, None, bounds.close);
        return Err(other());
    };
    let failed = match opened_rx.recv_timeout(bounds.open) {
        Ok(Ok(opened)) => {
            let running = Running {
                calls,
                closed,
                thread: Some(handle),
                shared,
                opened,
                close_bound: bounds.close,
            };
            return Ok((running, receivers));
        }
        Ok(Err(error)) => error,
        Err(RecvTimeoutError::Disconnected) => other(),
        Err(RecvTimeoutError::Timeout) => {
            tracing::warn!("opening a capture device did not finish in time");
            // From here a late answer cannot be sent, and the open gives up
            // at its next step: the thread tears down at once, before
            // streaming (or turning it off again).
            drop(opened_rx);
            stop(&calls, &shared, &closed, Some(handle), Duration::ZERO);
            return Err(other());
        }
    };
    stop(&calls, &shared, &closed, Some(handle), bounds.close);
    Err(failed)
}

/// The wake pipe's read end, closed when dropped.
struct WakeEnd<C: Calls> {
    calls: C,
    read: WakeRead,
}

impl<C: Calls> Drop for WakeEnd<C> {
    fn drop(&mut self) {
        if let Err(Errno(errno)) = self.calls.close(self.read.fd()) {
            tracing::debug!(errno, "closing the capture wake pipe failed");
        }
    }
}

/// Everything the capture thread owns.
struct Thread<C: Calls> {
    calls: C,
    node: PathBuf,
    /// Where the device nodes are (`/dev`).
    root: PathBuf,
    request: CaptureRequest,
    publisher: Publisher,
    wake: WakeEnd<C>,
    guard: OpenGuard,
    opened: SyncSender<Result<Opened, StageError>>,
    closed: SyncSender<()>,
    shared: Arc<Shared>,
}

/// What stays fixed for the capture thread's life, for the reopen.
struct Fixed<'a, C: Calls> {
    calls: &'a C,
    root: &'a Path,
    request: CaptureRequest,
    shared: &'a Shared,
}

impl<'a, C: Calls> Fixed<'a, C> {
    /// [`open_device`] with this thread's request and closing flag.
    fn open(&self, node: &Path, expect: Option<&Identity>) -> Result<Device<'a, C>, StageError> {
        let closing = &self.shared.closing;
        open_device(self.calls, node, self.request, closing, expect)
    }
}

/// The camera a reopen opens: the node of the last successful open and
/// what it answered there.
struct Camera {
    node: PathBuf,
    identity: Option<Identity>,
}

/// The capture thread's state across turns. Fields drop in order: the
/// publisher first, so every receiver is closed before the device's
/// teardown, which may block.
struct Live<'a, C: Calls> {
    publisher: Publisher,
    device: Option<Device<'a, C>>,
    /// Turns in a row that returned at once without a frame; kept across
    /// wakes, so a stream of empty wakes cannot hold the bound off.
    idle_turns: u32,
}

/// Set on the capture thread's way out, whatever the reason: from then on
/// the camera reads as closing, so `ask` does nothing and `reopening`
/// answers `false`; the wake pipe's write end, if the camera's drop has
/// not taken it yet, is closed under its lock, so no request writes to a
/// pipe whose reader is gone.
struct Gone<'a, C: Calls> {
    calls: &'a C,
    shared: &'a Shared,
}

impl<C: Calls> Drop for Gone<'_, C> {
    fn drop(&mut self) {
        self.shared.closing.store(true, SeqCst);
        if let Some(end) = lock(&self.shared.wake).take()
            && let Err(Errno(errno)) = self.calls.close_wake(end)
        {
            tracing::debug!(errno, "closing the capture wake pipe failed");
        }
    }
}

fn capture_thread<C: Calls>(thread: Thread<C>) {
    // Locals drop in reverse: the stream (publisher, then the device's
    // teardown), the closing flag, the wake pipe's read end, the guard, and
    // last the "closed" sender, whose drop is the answer `stop` waits for.
    let _closed = thread.closed;
    let _guard = thread.guard;
    let wake = thread.wake;
    let _gone = Gone {
        calls: &thread.calls,
        shared: &thread.shared,
    };
    let publisher = thread.publisher;
    let fixed = Fixed {
        calls: &thread.calls,
        root: &thread.root,
        request: thread.request,
        shared: &thread.shared,
    };
    let mut camera = Camera {
        node: thread.node,
        identity: None,
    };
    let Some(device) = first_open(&fixed, &mut camera, &thread.opened) else {
        return;
    };
    let mut live = Live {
        publisher,
        device: Some(device),
        idle_turns: 0,
    };
    loop {
        match turn(&mut live, &fixed, &wake.read) {
            Turn::PollFailed => break,
            // The device was released; the next turn parks.
            Turn::Ended => continue,
            Turn::Woken => {}
        }
        fixed.calls.drain(&wake.read);
        if fixed.shared.closing.load(SeqCst) {
            break;
        }
        after_wake(&mut live, &mut camera, &fixed);
    }
}

/// The first open, answered to `start`: the device, or `None` when it
/// failed or `start` stopped waiting (the device's drop then turns
/// streaming off again).
fn first_open<'a, C: Calls>(
    fixed: &Fixed<'a, C>,
    camera: &mut Camera,
    answer: &SyncSender<Result<Opened, StageError>>,
) -> Option<Device<'a, C>> {
    let opening = || fixed.open(&camera.node, None);
    let device = match catch_unwind(AssertUnwindSafe(opening)) {
        Ok(Ok(device)) => device,
        Ok(Err(error)) => {
            let _ = answer.send(Err(error));
            return None;
        }
        Err(_) => {
            let _ = answer.send(Err(other()));
            return None;
        }
    };
    camera.identity = Some(device.identity.clone());
    answer.send(Ok(device.opened)).is_ok().then_some(device)
}

/// What one turn of the thread led to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    /// The wake pipe was written to or its write end closed.
    Woken,
    /// The stream ended with an error already published; the device has
    /// been released.
    Ended,
    /// The park's `poll` failed: the thread ends rather than spin.
    PollFailed,
}

/// One stream run with the device, or one park without it.
fn turn<C: Calls>(live: &mut Live<'_, C>, fixed: &Fixed<'_, C>, wake: &WakeRead) -> Turn {
    let Some(device) = live.device.as_mut() else {
        return park(fixed.calls, wake);
    };
    let mut stream = Stream {
        publisher: &mut live.publisher,
        device,
        wake,
        shared: fixed.shared,
        idle_turns: live.idle_turns,
    };
    let flow = stream.run();
    live.idle_turns = stream.idle_turns;
    if flow == Flow::Ended {
        // Release the device (and the camera's light) now; the publisher
        // stays so receivers keep the error, and the guard stays, as the
        // macOS backend holds it in the camera's `SessionParts`.
        live.device = None;
        return Turn::Ended;
    }
    Turn::Woken
}

/// After a wake that was not the camera's drop: the cause asked, if any,
/// and a reopen pass if it acts. A request that does not act is taken
/// back only if no stronger one came meanwhile; that one's own byte is
/// still in the pipe and gets its turn. A pass that acted clears every
/// request made during it: they count as it.
fn after_wake<'a, C: Calls>(live: &mut Live<'a, C>, camera: &mut Camera, fixed: &Fixed<'a, C>) {
    let shared = fixed.shared;
    let cause = shared.pending.load(SeqCst);
    if cause == 0 {
        return;
    }
    if !shared.acts(fixed.calls.now()) {
        tracing::debug!("reopen not needed");
        let _ = (shared.pending).compare_exchange(cause, 0, SeqCst, SeqCst);
        return;
    }
    let pass = || reopen_pass(live, camera, cause, fixed);
    if catch_unwind(AssertUnwindSafe(pass)).is_err() {
        live.device = None;
        shared.end(CaptureErrorKind::Other);
        live.publisher.fail(other());
    }
    shared.pending.store(0, SeqCst);
}

/// A reopen that acts, in order: the device's teardown; the ended state
/// and "a buffer was seen" cleared; `capture(Timeout)` into every mailbox,
/// which displaces a waiting frame and makes the next frame start a new
/// capture generation; the counts read and the last reopen's record
/// cleared; then, unless the camera is closing, the open. Its failure is an ended stream: the error through
/// the receivers, the thread parked with the publisher kept.
fn reopen_pass<'a, C: Calls>(
    live: &mut Live<'a, C>,
    camera: &mut Camera,
    cause: u8,
    fixed: &Fixed<'a, C>,
) {
    let shared = fixed.shared;
    live.device = None;
    // Before the reset: a receiver that times out after it must not be
    // handed the old stream's ending.
    shared.ended.store(0, Relaxed);
    shared.seen.store(false, Relaxed);
    live.publisher
        .fail(StageError::capture(CaptureErrorKind::Timeout));
    let published = shared.published.load(SeqCst);
    let failed = shared.failed.load(SeqCst);
    *lock(&shared.acted) = None;
    if shared.closing.load(SeqCst) {
        return;
    }
    match reopen_device(camera, cause, fixed) {
        Ok(device) => {
            *lock(&shared.opened) = Some(device.opened);
            let began = fixed.calls.now();
            *lock(&shared.acted) = Some(Acted {
                published,
                failed,
                began,
            });
            live.idle_turns = 0;
            live.device = Some(device);
            tracing::info!("camera reopened");
        }
        Err(error) if !shared.closing.load(SeqCst) => {
            shared.end(kind_of(error));
            live.publisher.fail(error);
            tracing::info!(error = ?error.stage, "camera reopen failed");
        }
        Err(_) => {}
    }
}

/// The device a reopen opens: the camera at the recorded node, if it is
/// still among the nodes and answers with the recorded identity; else
/// `NotFound`, except for the user's request under
/// `WhenGone::OpenDefault`, which opens the camera a fresh start would open
/// (the first listed), once. `Busy` or a refused
/// access at the recorded node is that error, with no fallback. The node
/// and identity of what was opened are recorded for the next reopen.
fn reopen_device<'a, C: Calls>(
    camera: &mut Camera,
    cause: u8,
    fixed: &Fixed<'a, C>,
) -> Result<Device<'a, C>, StageError> {
    let present = video_nodes(fixed.root).contains(&camera.node);
    let at_node = if present {
        fixed.open(&camera.node, camera.identity.as_ref())
    } else {
        Err(StageError::capture(CaptureErrorKind::NotFound))
    };
    let (node, device) = match at_node {
        Ok(device) => (camera.node.clone(), device),
        Err(error)
            if kind_of(error) == CaptureErrorKind::NotFound
                && cause == rank(ReopenCause::User)
                && fixed.request.when_gone == WhenGone::OpenDefault =>
        {
            let node = default_node(fixed)?;
            let device = fixed.open(&node, None)?;
            (node, device)
        }
        Err(error) => return Err(error),
    };
    camera.identity = Some(device.identity.clone());
    camera.node = node;
    Ok(device)
}

/// The first camera listed under the thread's device root: the one a
/// fresh start opens. `NotFound` when none is listed.
fn default_node<C: Calls>(fixed: &Fixed<'_, C>) -> Result<PathBuf, StageError> {
    let cameras = list_cameras(fixed.calls, &video_nodes(fixed.root))?;
    let first = cameras.into_iter().next();
    first
        .map(|camera| PathBuf::from(camera.id.0))
        .ok_or(StageError::capture(CaptureErrorKind::NotFound))
}

/// The open device: the node, its mappings and what was started, torn
/// down in Chromium's order when dropped.
pub(crate) struct Device<'a, C: Calls> {
    /// Closed after `Drop::drop` (fields drop after it).
    node: OpenNode<'a, C>,
    calls: &'a C,
    mappings: Vec<C::Mapping>,
    /// The Motion-JPEG decode's buffers; `None` for YUYV.
    decoder: Option<Decoder>,
    requested: bool,
    streaming: bool,
    granted: Granted,
    opened: Opened,
    identity: Identity,
}

/// `Other` once `closing` is set: an open checks it between its steps, so
/// the camera's drop during a slow open never leaves a stream started.
fn given_up(closing: &AtomicBool) -> Result<(), StageError> {
    if closing.load(SeqCst) {
        return Err(other());
    }
    Ok(())
}

/// The device at `node` streaming YUYV or Motion-JPEG for `request`, or
/// why not. With `expect`, a node that answers `QUERYCAP` with another
/// identity is `NotFound` before anything is configured. Gives up with
/// `Other` once `closing` is set: after that check, after the format and
/// rate, and after the buffers are mapped, before `STREAMON`.
pub(crate) fn open_device<'a, C: Calls>(
    calls: &'a C,
    node: &Path,
    request: CaptureRequest,
    closing: &AtomicBool,
    expect: Option<&Identity>,
) -> Result<Device<'a, C>, StageError> {
    let (open, modes) = open_camera(calls, node)?;
    let identity = open.identity(node);
    if expect.is_some_and(|expected| *expected != identity) {
        tracing::info!("another camera answers at the camera's node");
        return Err(StageError::capture(CaptureErrorKind::NotFound));
    }
    given_up(closing)?;
    let chosen = choose_mode(&modes, request.output_size, request.fps)?;
    let granted = set_format(calls, open.fd(), chosen)?;
    let interval = set_rate(calls, open.fd(), chosen)?;
    given_up(closing)?;
    let fps = f64::from(interval.denominator) / f64::from(interval.numerator);
    let opened = Opened {
        active: ActiveFormat {
            size: granted.size,
            code: chosen.pixel_format.to_le_bytes(),
            min_fps: fps,
            max_fps: fps,
        },
        colour: granted.colour,
    };
    let mut device = Device {
        node: open,
        calls,
        mappings: Vec::new(),
        decoder: None,
        requested: false,
        streaming: false,
        granted,
        opened,
        identity,
    };
    device.map_buffers_and_decoder(chosen)?;
    given_up(closing)?;
    device.start()?;
    Ok(device)
}

/// The error for a refused ioctl: `EBUSY` is `Busy` (GStreamer reports
/// `EBUSY` on `S_FMT` as "Device busy"), a gone device `NotFound`, the
/// rest `Other`.
fn call_error(Errno(errno): Errno) -> StageError {
    tracing::warn!(errno, "a capture device refused a call");
    let kind = match errno {
        libc::EBUSY => CaptureErrorKind::Busy,
        libc::ENODEV | libc::ENXIO => CaptureErrorKind::NotFound,
        _ => CaptureErrorKind::Other,
    };
    StageError::capture(kind)
}

/// `S_FMT` with the chosen mode; the granted size and code must be the
/// chosen ones (FFmpeg fails on a changed pixel format, L3; a changed size
/// would no longer be the mode chosen for the output).
///
/// The field is `V4L2_FIELD_ANY`, as Chromium (`FillV4L2Format` zeroes the
/// format, `v4l2_capture_delegate.cc` L112-121; `TRY_FMT` with
/// `V4L2_FIELD_ANY`, `video_capture_device_factory_v4l2.cc` L331),
/// libwebrtc (zeroed, `video_capture_v4l2.cc` L203) and FFmpeg
/// (`libavdevice/v4l2.c` L228) ask; OBS keeps the driver's own field
/// (`v4l2-helpers.c` L201-219). The granted field is not checked: FFmpeg
/// (L251-255) and GStreamer (`gst_v4l2_object_get_interlace_mode`) accept
/// an interlaced one, the others do not look. An alternate-field buffer is
/// shorter than `stride × height` and is skipped as a short frame.
fn set_format<C: Calls>(calls: &C, fd: Fd, chosen: Chosen) -> Result<Granted, StageError> {
    let mut format = Format::zeroed();
    format.type_ = BUF_TYPE_VIDEO_CAPTURE;
    format.pix.width = chosen.size.width();
    format.pix.height = chosen.size.height();
    format.pix.pixelformat = chosen.pixel_format;
    format.pix.field = FIELD_ANY;
    calls.set_format(fd, &mut format).map_err(call_error)?;
    let pix = format.pix;
    let same = [pix.pixelformat, pix.width, pix.height]
        == [
            chosen.pixel_format,
            chosen.size.width(),
            chosen.size.height(),
        ];
    if !same {
        tracing::warn!("a capture device granted another format than the one chosen");
        return Err(StageError::capture(CaptureErrorKind::FormatNotOffered));
    }
    if chosen.pixel_format == PIX_FMT_MJPEG {
        return Ok(jpeg_layout(&pix, chosen.size));
    }
    yuyv_layout(&pix, chosen.size).ok_or_else(|| {
        tracing::warn!(
            bytesperline = pix.bytesperline,
            sizeimage = pix.sizeimage,
            "a capture device granted a layout that does not hold its frame"
        );
        other()
    })
}

/// The granted YUYV layout, in checked arithmetic: `bytesperline` of 0 is
/// read as `width × 2` (the kernel's own header: "for padding, zero if
/// unused", `videodev2.h` L496 of `linux-libc-dev` 6.12.118-1); a stride
/// below one row, or `stride × height` above `sizeimage`, is refused.
pub(crate) fn yuyv_layout(pix: &PixFormat, size: FrameSize) -> Option<Granted> {
    let row = size.width().checked_mul(2)?;
    let stride = if pix.bytesperline == 0 {
        row
    } else {
        pix.bytesperline
    };
    let frame_len = stride.checked_mul(size.height())?;
    if stride < row || frame_len > pix.sizeimage {
        return None;
    }
    Some(Granted {
        size,
        stride,
        frame_len,
        sizeimage: pix.sizeimage,
        colour: colour_of(pix),
    })
}

/// A Motion-JPEG frame's layout: no stride or fixed length (a frame is as
/// long as it compresses to), each buffer holding `sizeimage`; the decoded
/// picture is BGRA, full range, no matrix.
fn jpeg_layout(pix: &PixFormat, size: FrameSize) -> Granted {
    Granted {
        size,
        stride: 0,
        frame_len: 0,
        sizeimage: pix.sizeimage,
        colour: Colour {
            range: ColourRange::Full,
            matrix: None,
        },
    }
}

/// The range and matrix the device states. `DEFAULT` values resolve by the
/// kernel's own macros (`videodev2.h` of `linux-libc-dev` 6.12.118-1:
/// `V4L2_MAP_YCBCR_ENC_DEFAULT` L362-367, `V4L2_MAP_QUANTIZATION_DEFAULT`
/// L386-388), so a UVC camera's default (colorspace SRGB) is BT.601
/// limited range. An encoding the crate has no matrix for (BT.2020,
/// SMPTE 240M) falls back to the size rule of `matrix: None` and is
/// logged.
pub(crate) fn colour_of(pix: &PixFormat) -> Colour {
    let encoding = match pix.ycbcr_enc {
        YCBCR_ENC_DEFAULT => match pix.colorspace {
            COLORSPACE_REC709 | COLORSPACE_DCI_P3 => YCBCR_ENC_709,
            COLORSPACE_BT2020 => YCBCR_ENC_BT2020,
            COLORSPACE_SMPTE240M => YCBCR_ENC_SMPTE240M,
            _ => YCBCR_ENC_601,
        },
        stated => stated,
    };
    let quantization = match pix.quantization {
        // YUYV is neither RGB nor HSV, so only the colorspace decides.
        QUANTIZATION_DEFAULT if pix.colorspace == COLORSPACE_JPEG => QUANTIZATION_FULL_RANGE,
        stated => stated,
    };
    let matrix = match encoding {
        YCBCR_ENC_601 | YCBCR_ENC_XV601 => Some(Matrix::Bt601),
        YCBCR_ENC_709 | YCBCR_ENC_XV709 => Some(Matrix::Bt709),
        _ => {
            tracing::info!(
                encoding,
                "a capture device's YCbCr encoding has no matrix here"
            );
            None
        }
    };
    let range = if quantization == QUANTIZATION_FULL_RANGE {
        ColourRange::Full
    } else {
        ColourRange::Limited
    };
    Colour { range, matrix }
}

/// `S_PARM` with the chosen interval only when `G_PARM` reports the
/// capability (Chromium, `v4l2_capture_delegate.cc` L417-431; libwebrtc,
/// `video_capture_v4l2.cc` L254-272); the interval the driver granted,
/// else the chosen one. A failing `S_PARM` fails the open, as Chromium
/// does (`v4l2_capture_delegate.cc` L424-427, "Failed to set camera
/// framerate"); libwebrtc logs it and goes on (`video_capture_v4l2.cc`
/// L265-268).
fn set_rate<C: Calls>(calls: &C, fd: Fd, chosen: Chosen) -> Result<Fract, StageError> {
    let mut parm = StreamParm::zeroed();
    parm.type_ = BUF_TYPE_VIDEO_CAPTURE;
    let settable =
        calls.get_parm(fd, &mut parm).is_ok() && parm.capture.capability & CAP_TIMEPERFRAME != 0;
    if !settable {
        return Ok(chosen.interval);
    }
    // Set again: `G_PARM` wrote the whole structure.
    parm.type_ = BUF_TYPE_VIDEO_CAPTURE;
    parm.capture.timeperframe = chosen.interval;
    calls.set_parm(fd, &mut parm).map_err(call_error)?;
    let granted = parm.capture.timeperframe;
    if granted.numerator == 0 || granted.denominator == 0 {
        return Ok(chosen.interval);
    }
    Ok(granted)
}

/// A `v4l2_buffer` naming buffer `index` of the memory-mapped capture
/// queue.
fn buffer(index: u32) -> Buffer {
    let mut buffer = Buffer::zeroed();
    buffer.index = index;
    buffer.type_ = BUF_TYPE_VIDEO_CAPTURE;
    buffer.memory = MEMORY_MMAP;
    buffer
}

impl<C: Calls> Device<'_, C> {
    /// `REQBUFS(4)`, at least 2 and at most `VIDEO_MAX_FRAME` granted;
    /// `QUERYBUF` and `mmap` each, every buffer holding `sizeimage`; the
    /// largest buffer's length.
    fn map_buffers(&mut self) -> Result<u32, StageError> {
        let fd = self.node.fd();
        let mut request = RequestBuffers::zeroed();
        request.count = BUFFERS;
        request.type_ = BUF_TYPE_VIDEO_CAPTURE;
        request.memory = MEMORY_MMAP;
        self.calls
            .request_buffers(fd, &mut request)
            .map_err(call_error)?;
        self.requested = true;
        if !(MIN_BUFFERS..=VIDEO_MAX_FRAME).contains(&request.count) {
            tracing::warn!(
                count = request.count,
                "a capture device granted too few buffers"
            );
            return Err(other());
        }
        let mut largest = 0;
        for index in 0..request.count {
            let mut queried = buffer(index);
            self.calls
                .query_buffer(fd, &mut queried)
                .map_err(call_error)?;
            if queried.length == 0 || queried.length < self.granted.sizeimage {
                tracing::warn!(
                    length = queried.length,
                    "a capture buffer does not hold its frame"
                );
                return Err(other());
            }
            let mapping = (self.calls)
                .mmap(fd, queried.length, queried.m.offset)
                .map_err(call_error)?;
            self.mappings.push(mapping);
            largest = largest.max(queried.length);
        }
        Ok(largest)
    }

    /// [`Device::map_buffers`], then for Motion-JPEG the decode's buffers.
    fn map_buffers_and_decoder(&mut self, chosen: Chosen) -> Result<(), StageError> {
        let largest = self.map_buffers()?;
        if chosen.pixel_format == PIX_FMT_MJPEG {
            let decoder = Decoder::new(self.granted.size, largest).ok_or_else(|| {
                tracing::warn!("the Motion-JPEG buffers could not be allocated");
                other()
            })?;
            self.decoder = Some(decoder);
        }
        Ok(())
    }

    /// Queues every buffer and starts streaming.
    fn start(&mut self) -> Result<(), StageError> {
        let fd = self.node.fd();
        for index in 0..self.mappings.len() {
            let index = u32::try_from(index).map_err(|_| other())?;
            (self.calls.queue_buffer(fd, &mut buffer(index))).map_err(call_error)?;
        }
        (self.calls.stream_on(fd, BUF_TYPE_VIDEO_CAPTURE)).map_err(call_error)?;
        self.streaming = true;
        Ok(())
    }
}

impl<C: Calls> Drop for Device<'_, C> {
    fn drop(&mut self) {
        let fd = self.node.fd();
        if self.streaming
            && let Err(Errno(errno)) = self.calls.stream_off(fd, BUF_TYPE_VIDEO_CAPTURE)
        {
            tracing::warn!(errno, "STREAMOFF failed");
        }
        self.mappings.clear();
        if self.requested {
            let mut release = RequestBuffers::zeroed();
            release.type_ = BUF_TYPE_VIDEO_CAPTURE;
            release.memory = MEMORY_MMAP;
            if let Err(Errno(errno)) = self.calls.request_buffers(fd, &mut release) {
                tracing::warn!(errno, "REQBUFS(0) failed");
            }
        }
    }
}

/// What one turn of the loop leads to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Flow {
    Next,
    /// The wake pipe was written to or its write end closed.
    Woken,
    /// The stream ended with an error already published.
    Ended,
}

/// One run of the loop on the capture thread, over the thread's
/// publisher and device.
pub(crate) struct Stream<'s, 'a, C: Calls> {
    pub(crate) publisher: &'s mut Publisher,
    pub(crate) device: &'s mut Device<'a, C>,
    pub(crate) wake: &'s WakeRead,
    pub(crate) shared: &'s Shared,
    /// Turns in a row that returned at once without a frame.
    pub(crate) idle_turns: u32,
}

/// Waits on the wake pipe alone (`Calls::poll` with a negative device)
/// until it is written to or its write end closes: the camera's drop
/// closes it, which makes the read end report hang-up, so this ends
/// without a timeout even when the wake write failed. A `poll` error is
/// `PollFailed` rather than a spin.
fn park<C: Calls>(calls: &C, wake: &WakeRead) -> Turn {
    loop {
        match calls.poll(Fd(-1), wake, Duration::MAX) {
            Ok(Ready { woken: true, .. }) => return Turn::Woken,
            Err(_) => return Turn::PollFailed,
            Ok(_) => {}
        }
    }
}

impl<C: Calls> Stream<'_, '_, C> {
    /// Runs the loop until a wake (`Woken`) or the stream ends
    /// with an error already published (`Ended`). A panic in the loop ends
    /// it with `Other`.
    fn run(&mut self) -> Flow {
        loop {
            match catch_unwind(AssertUnwindSafe(|| self.step())) {
                Ok(Flow::Next) => {}
                Ok(flow) => return flow,
                Err(_) => return self.end(CaptureErrorKind::Other),
            }
        }
    }

    /// A turn that returned at once without a frame; `Other` once there
    /// were [`MAX_IDLE_TURNS`] in a row.
    fn idle(&mut self) -> Flow {
        self.idle_turns += 1;
        if self.idle_turns < MAX_IDLE_TURNS {
            return Flow::Next;
        }
        tracing::warn!("a capture device kept answering EAGAIN");
        self.end(CaptureErrorKind::Other)
    }

    /// Records why the stream ended, for the timeout hook, then tells
    /// every receiver.
    fn end(&mut self, kind: CaptureErrorKind) -> Flow {
        self.shared.end(kind);
        self.publisher.fail(StageError::capture(kind));
        Flow::Ended
    }

    /// One wait and what follows it.
    pub(crate) fn step(&mut self) -> Flow {
        let fd = self.device.node.fd();
        match self.device.calls.poll(fd, self.wake, POLL_TIMEOUT) {
            Err(Errno(libc::EAGAIN)) => self.idle(),
            Err(Errno(errno)) => {
                tracing::warn!(errno, "polling a capture device failed");
                self.end(CaptureErrorKind::Other)
            }
            Ok(Ready { woken: true, .. }) => Flow::Woken,
            Ok(Ready {
                frame,
                device_error,
                ..
            }) if frame || device_error => self.dequeue(device_error),
            Ok(_) => {
                self.idle_turns = 0;
                Flow::Next
            }
        }
    }

    /// Dequeues one buffer, publishes it if it holds a whole frame, and
    /// requeues it.
    ///
    /// After `poll` reported an error or hang-up (`device_error`) the one
    /// `DQBUF` says which: an unregistered node makes `poll` answer
    /// `EPOLLERR | EPOLLHUP | EPOLLPRI` and never readable, and every ioctl
    /// `-ENODEV` (`drivers/media/v4l2-core/v4l2-dev.c`, `v4l2_poll` L341-357
    /// and `v4l2_ioctl` L359-371, torvalds/linux at 19cc08c1a6a6), so an
    /// unplug is `ENODEV` → `NotFound` whichever bits a kernel sets; another
    /// errno, or nothing to dequeue, is `Other`; a frame is a frame.
    fn dequeue(&mut self, device_error: bool) -> Flow {
        let fd = self.device.node.fd();
        let mut taken = buffer(0);
        match self.device.calls.dequeue_buffer(fd, &mut taken) {
            Ok(()) => self.idle_turns = 0,
            Err(Errno(libc::EAGAIN)) if device_error => {
                tracing::warn!("a capture device reported an error");
                return self.end(CaptureErrorKind::Other);
            }
            Err(Errno(libc::EAGAIN)) => return self.idle(),
            Err(Errno(libc::ENODEV)) => return self.end(CaptureErrorKind::NotFound),
            Err(Errno(errno)) => {
                tracing::warn!(errno, "DQBUF failed");
                return self.end(CaptureErrorKind::Other);
            }
        }
        let index = usize::try_from(taken.index).ok();
        let Some(mapping) = index.and_then(|index| self.device.mappings.get(index)) else {
            tracing::warn!("a capture device returned a buffer it was never given");
            return self.end(CaptureErrorKind::Other);
        };
        // After the index check: a buffer the device was never given is no arrival.
        self.shared.seen.store(true, Relaxed);
        let decoder = self.device.decoder.as_mut();
        match picture_or_refusal(mapping, &taken, &self.device.granted, decoder) {
            Ok(picture) => {
                self.publisher.publish(&picture, self.device.calls.now());
                (self.shared.pool_drops).store(self.publisher.dropped_frames(), Relaxed);
            }
            Err(Refusal::Flagged) => _ = self.shared.flagged.fetch_add(1, Relaxed),
            Err(Refusal::OutOfBounds) => _ = self.shared.skipped.fetch_add(1, Relaxed),
            Err(Refusal::Undecoded) => _ = self.shared.undecoded.fetch_add(1, Relaxed),
        }
        match self.device.calls.queue_buffer(fd, &mut buffer(taken.index)) {
            Ok(()) => Flow::Next,
            Err(Errno(errno)) => {
                tracing::warn!(errno, "QBUF failed");
                self.end(CaptureErrorKind::Other)
            }
        }
    }
}

/// Why a dequeued frame is skipped; each kind has its own counter in
/// [`Shared`].
enum Refusal {
    /// The driver flagged the buffer as damaged.
    Flagged,
    /// `bytesused` zero or beyond the mapping, or a YUYV frame shorter
    /// than `stride × height`.
    OutOfBounds,
    /// The decoder refused the Motion-JPEG frame.
    Undecoded,
}

/// The picture in `mapping`, or the first check it fails: the error flag
/// (skipped and requeued, as OBS does: `plugins/linux-v4l2/v4l2-input.c`
/// L249-252 and L272-276 at 33.0.3; FFmpeg's `libavdevice/v4l2.c` hands on
/// an empty packet instead), then
/// `bytesused`, then YUYV's length or the decoder (`Some` for
/// Motion-JPEG). The flag comes first so a damaged buffer counts as
/// damaged whatever its length.
fn picture_or_refusal<'a>(
    mapping: &'a impl Mapping,
    taken: &Buffer,
    granted: &'a Granted,
    decoder: Option<&'a mut Decoder>,
) -> Result<SourcePicture<'a>, Refusal> {
    if taken.flags & BUF_FLAG_ERROR != 0 {
        return Err(Refusal::Flagged);
    }
    let bytes = mapping.bytes(taken.bytesused).ok_or(Refusal::OutOfBounds)?;
    match decoder {
        None => yuyv_picture(granted, bytes).ok_or(Refusal::OutOfBounds),
        Some(decoder) => decoder.decode(bytes).ok_or(Refusal::Undecoded),
    }
}

/// The YUYV picture in `bytes`, or `None` when they are shorter than
/// `stride × height`.
fn yuyv_picture<'m>(granted: &Granted, bytes: &'m [u8]) -> Option<SourcePicture<'m>> {
    let bytes = bytes.get(..usize::try_from(granted.frame_len).ok()?)?;
    Some(SourcePicture {
        size: granted.size,
        planes: SourcePlanes::Yuy2(Plane {
            bytes,
            stride: usize::try_from(granted.stride).ok()?,
        }),
        range: granted.colour.range,
        matrix: granted.colour.matrix,
    })
}

#[cfg(test)]
mod tests;
