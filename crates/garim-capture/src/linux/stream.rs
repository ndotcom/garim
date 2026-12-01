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
//! what it built. A thread stuck in an ioctl that never returns keeps the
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
//! camera is released and its light goes off) and parks on the wake pipe
//! until the camera drops, keeping the publisher, so the receivers'
//! timeout hook keeps reporting the error.
//!
//! Teardown is the drop of values the thread owns, in Chromium's order
//! (`v4l2_capture_delegate.cc` L1203-1218): the publisher (closing every mailbox), then `STREAMOFF`, the
//! unmapping, `REQBUFS(0)` and `close` of the device, then the wake pipe's
//! read end, then the guard, and last the "closed" answer the camera's
//! drop waits at most [`Bounds::close`] for (ADR-0008) before detaching.
//! A panic anywhere on the thread drops the same values in the same order.
//!
//! `V4L2_EVENT_SOURCE_CHANGE` is not subscribed to: a resolution change
//! reaches the loop as frames whose length no longer fits, which are
//! skipped and counted.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use garim_core::{CaptureErrorKind, FrameSize, StageError};

use super::calls::{Calls, Errno, Fd, Mapping, Ready, WakeRead, WakeWrite};
use super::choose::{Chosen, choose_mode};
use super::mjpeg::Decoder;
use super::nodes::{OpenNode, open_camera};
use super::sys::{
    BUF_FLAG_ERROR, BUF_TYPE_VIDEO_CAPTURE, Buffer, CAP_TIMEPERFRAME, COLORSPACE_BT2020,
    COLORSPACE_DCI_P3, COLORSPACE_JPEG, COLORSPACE_REC709, COLORSPACE_SMPTE240M, FIELD_ANY, Format,
    Fract, MEMORY_MMAP, PIX_FMT_MJPEG, PixFormat, QUANTIZATION_DEFAULT, QUANTIZATION_FULL_RANGE,
    RequestBuffers, StreamParm, VIDEO_MAX_FRAME, YCBCR_ENC_601, YCBCR_ENC_709, YCBCR_ENC_BT2020,
    YCBCR_ENC_DEFAULT, YCBCR_ENC_SMPTE240M, YCBCR_ENC_XV601, YCBCR_ENC_XV709, Zeroed,
};
use crate::capture::{ActiveFormat, CaptureRequest, Diagnostics};
use crate::convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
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

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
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

/// What the capture thread and the camera's owner share: atomics only.
#[derive(Default)]
pub(crate) struct Shared {
    /// 0 while streaming, else the code of the kind the stream ended with.
    ended: AtomicU8,
    /// A buffer the device was given has been dequeued.
    seen: AtomicBool,
    pool_drops: AtomicU64,
    /// Frames skipped for `bytesused` zero or beyond the mapping, or
    /// shorter than `stride × height` (YUYV).
    skipped: AtomicU64,
    /// Frames skipped because the driver flagged them as damaged.
    flagged: AtomicU64,
    /// Frames skipped: a Motion-JPEG frame the decoder refuses.
    undecoded: AtomicU64,
}

impl Shared {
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
    wake: Option<WakeWrite>,
    closed: Receiver<()>,
    thread: Option<JoinHandle<()>>,
    shared: Arc<Shared>,
    opened: Opened,
    close_bound: Duration,
}

impl<C: Calls + Clone + 'static> Running<C> {
    /// What the camera has seen. Each skipped frame is counted once, by
    /// the first check it fails: the error flag (`flagged`), then
    /// `bytesused` and YUYV's length (`out_of_bounds`), then the
    /// Motion-JPEG decode (`undecoded`). `late_drops` and `unknown_code`
    /// are always 0 (V4L2 reports neither).
    pub(crate) fn diagnostics(&self) -> Diagnostics {
        let seen = self.shared.seen.load(Relaxed);
        let code = self.opened.active.code;
        Diagnostics {
            active: self.opened.active,
            requested_code: code,
            last_buffer_code: seen.then_some(code),
            last_matrix: self.opened.colour.matrix.filter(|_| seen),
            pool_drops: self.shared.pool_drops.load(Relaxed),
            late_drops: 0,
            unknown_code: 0,
            out_of_bounds: self.shared.skipped.load(Relaxed),
            flagged: self.shared.flagged.load(Relaxed),
            undecoded: self.shared.undecoded.load(Relaxed),
        }
    }
}

impl<C: Calls + Clone + 'static> Drop for Running<C> {
    fn drop(&mut self) {
        if let (Some(wake), Some(thread)) = (self.wake.take(), self.thread.take()) {
            stop(&self.calls, wake, &self.closed, thread, self.close_bound);
        }
    }
}

/// Wakes the thread and closes the write end, which makes the read end
/// report hang-up, so the thread is told even when the write fails; then
/// waits at most `bound` for the thread's end and joins it, or detaches it.
fn stop<C: Calls>(
    calls: &C,
    wake: WakeWrite,
    closed: &Receiver<()>,
    thread: JoinHandle<()>,
    bound: Duration,
) {
    if let Err(Errno(errno)) = calls.wake(&wake) {
        tracing::debug!(errno, "waking the capture thread failed");
    }
    if let Err(Errno(errno)) = calls.close_wake(wake) {
        tracing::debug!(errno, "closing the capture wake pipe failed");
    }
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

/// Opens the camera at `node` on a capture thread and starts streaming.
/// Fails with `Busy` while another camera of this process is open (or a
/// thread still holds one), `FormatNotOffered` when no YUYV or Motion-JPEG
/// mode crops to the output, the device's own error kind for a refused
/// call, and `Other` for buffers that cannot be allocated or when the
/// thread does not answer within `bounds.open`.
pub(crate) fn start<C: Calls + Clone + 'static>(
    calls: C,
    node: PathBuf,
    request: CaptureRequest,
    bounds: Bounds,
) -> Result<(Running<C>, Vec<FrameReceiver>), StageError> {
    let guard = OpenGuard::acquire()?;
    let shared = Arc::new(Shared::default());
    let hook_shared = Arc::clone(&shared);
    let hook: TimeoutHook = Arc::new(move || hook_shared.ended());
    let (publisher, receivers) = hand_off(request.output_size, request.consumers, Some(hook))?;
    let (read, wake) = calls.wake_pipe().map_err(|_| other())?;
    let read = WakeEnd {
        calls: calls.clone(),
        read,
    };
    let (opened_tx, opened_rx) = sync_channel(1);
    let (closed_tx, closed) = sync_channel(1);
    let thread = Thread {
        calls: calls.clone(),
        node,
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
        let _ = calls.close_wake(wake);
        return Err(other());
    };
    match opened_rx.recv_timeout(bounds.open) {
        Ok(Ok(opened)) => {
            let running = Running {
                calls,
                wake: Some(wake),
                closed,
                thread: Some(handle),
                shared,
                opened,
                close_bound: bounds.close,
            };
            Ok((running, receivers))
        }
        Ok(Err(error)) => {
            stop(&calls, wake, &closed, handle, bounds.close);
            Err(error)
        }
        Err(RecvTimeoutError::Disconnected) => {
            stop(&calls, wake, &closed, handle, bounds.close);
            Err(other())
        }
        Err(RecvTimeoutError::Timeout) => {
            tracing::warn!("opening a capture device did not finish in time");
            // From here a late answer cannot be sent: the thread tears
            // down at once, before streaming (or turning it off again).
            drop(opened_rx);
            stop(&calls, wake, &closed, handle, Duration::ZERO);
            Err(other())
        }
    }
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
    request: CaptureRequest,
    publisher: Publisher,
    wake: WakeEnd<C>,
    guard: OpenGuard,
    opened: SyncSender<Result<Opened, StageError>>,
    closed: SyncSender<()>,
    shared: Arc<Shared>,
}

fn capture_thread<C: Calls>(thread: Thread<C>) {
    // Locals drop in reverse: the stream (publisher, then the device's
    // teardown), the wake pipe's read end, the guard, and last the
    // "closed" sender, whose drop is the answer `stop` waits for.
    let _closed = thread.closed;
    let _guard = thread.guard;
    let wake = thread.wake;
    let publisher = thread.publisher;
    let opening = || open_device(&thread.calls, &thread.node, thread.request);
    let device = match catch_unwind(AssertUnwindSafe(opening)) {
        Ok(Ok(device)) => device,
        Ok(Err(error)) => {
            let _ = thread.opened.send(Err(error));
            return;
        }
        Err(_) => {
            let _ = thread.opened.send(Err(other()));
            return;
        }
    };
    if thread.opened.send(Ok(device.opened)).is_err() {
        // The caller gave up waiting and dropped the receiving end: tear
        // down what was built (the device's drop turns streaming off).
        return;
    }
    let mut stream = Stream {
        publisher,
        device,
        wake: &wake.read,
        shared: &thread.shared,
        idle_turns: 0,
    };
    if stream.run() == Flow::Ended {
        // Release the device (and the camera's light) now; the publisher
        // stays so receivers keep the error until the camera drops. The
        // guard stays until then too, as the macOS backend holds it in the
        // camera's `SessionParts`.
        let Stream {
            publisher, device, ..
        } = stream;
        drop(device);
        park(&thread.calls, &wake.read);
        drop(publisher);
    }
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
}

/// The device at `node` streaming YUYV or Motion-JPEG for `request`, or
/// why not.
pub(crate) fn open_device<'a, C: Calls>(
    calls: &'a C,
    node: &Path,
    request: CaptureRequest,
) -> Result<Device<'a, C>, StageError> {
    let (node, modes) = open_camera(calls, node)?;
    let chosen = choose_mode(&modes, request.output_size, request.fps)?;
    let granted = set_format(calls, node.fd(), chosen)?;
    let interval = set_rate(calls, node.fd(), chosen)?;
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
        node,
        calls,
        mappings: Vec::new(),
        decoder: None,
        requested: false,
        streaming: false,
        granted,
        opened,
    };
    let largest = device.map_buffers()?;
    if chosen.pixel_format == PIX_FMT_MJPEG {
        let decoder = Decoder::new(granted.size, largest).ok_or_else(|| {
            tracing::warn!("the Motion-JPEG buffers could not be allocated");
            other()
        })?;
        device.decoder = Some(decoder);
    }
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
    /// The camera dropped.
    Woken,
    /// The stream ended with an error already published.
    Ended,
}

/// The loop's state on the capture thread. Fields drop in order: the
/// publisher first, so every receiver is closed before the device's
/// teardown, which may block.
pub(crate) struct Stream<'a, C: Calls> {
    pub(crate) publisher: Publisher,
    pub(crate) device: Device<'a, C>,
    pub(crate) wake: &'a WakeRead,
    pub(crate) shared: &'a Shared,
    /// Turns in a row that returned at once without a frame.
    pub(crate) idle_turns: u32,
}

/// Waits on the wake pipe alone (`Calls::poll` with a negative device)
/// until the camera drops: its drop closes the write end, which makes the
/// read end report hang-up, so this ends without a timeout even when the
/// wake write failed. A `poll` error ends it rather than spinning.
fn park<C: Calls>(calls: &C, wake: &WakeRead) {
    loop {
        match calls.poll(Fd(-1), wake, Duration::MAX) {
            Ok(Ready { woken: true, .. }) | Err(_) => return,
            Ok(_) => {}
        }
    }
}

impl<C: Calls> Stream<'_, C> {
    /// Runs the loop until the camera drops (`Woken`) or the stream ends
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
