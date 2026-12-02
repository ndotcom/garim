// SPDX-License-Identifier: GPL-3.0-or-later
//! Reopening the camera inside a running hand-off.
//!
//! The camera's session parts live behind one lock in [`Inner`], shared by
//! the owner (`camera_diagnostics`, `Drop`) and the camera's private serial
//! reopen queue, so start, stop and reconfigure never overlap. A handle
//! merges its cause into the request and queues one block. A block takes
//! the strongest cause asked and makes one pass; requests made before its
//! read, or during a pass that acted, join it, so a fresh session is never
//! torn down by a request made while it started. For a camera opened with
//! `WhenGone::OpenDefault`, a user's request merged before the pass
//! decides on a second lookup keeps its fall-back to the camera a start
//! would open; one made after that, while the pass that acted finishes, is
//! absorbed by it. A camera opened with `WhenGone::NotFound` is never
//! replaced: the find is asked once, for the same id, never as the
//! user's ([`find_cause`]), so a user's choice of camera is not undone by
//! a retry. A pass that did nothing clears only
//! the cause it ran with, so a stronger cause asked after its read is run
//! by a block queued behind it. The limit: a request of equal or weaker
//! rank made after a declined pass read the cause is dropped with it, even
//! if the camera's state changed meanwhile; the fact then reads false, and
//! the user or the next retry can ask again. All three backends share this
//! rule: a declined pass clears with a compare-exchange of the cause it ran
//! with, here as in `linux/stream.rs` `after_wake` and `windows/owner.rs`
//! `run_reopen`. A reopen that acts reuses the `AVCaptureSession`, as OBS
//! (`plugins/mac-avcapture/OBSAVCapture.m` L193-251 at obs-studio
//! 6b65810), libwebrtc (`sdk/objc/components/capturer/
//! RTCCameraVideoCapturer.m` L542-565 at webrtc db2fab0) and Apple's AVCam
//! sample (`CaptureService.swift`, `reconnectVideoInput`) do, and replaces
//! its input and output as Chromium does
//! (`media/capture/video/apple/video_capture_device_avfoundation.mm`
//! L452-478 at chromium 345b502), through the one start path `open` uses.
//! The blocking `startRunning` runs on a serial queue, as Apple asks
//! (`AVCaptureSession.h`, `startRunning`) and as OBS (L47) and libwebrtc
//! (L161-238) do.
//!
//! In order, a reopen that acts: stops the session and drains its
//! delegate, so no callback of the old run publishes after; puts
//! `capture(Timeout)` in every mailbox, which displaces a waiting frame
//! and makes the next frame start a new capture generation; looks the
//! device up and checks access; begins the new session's state (serial,
//! device id and instance, flags) with what it found; starts. A frame a
//! receiver took just before the reset can still be shown; it passes the
//! cover policy as every frame does. A runtime error of the old run that
//! AVFoundation posts late, on the same session object, reaches the new
//! run's observers: it gives the neutral frame and a standing error, which
//! a further reopen answers. A reopen that fails stops the session again
//! and reports its error through the receivers; the camera stays open but
//! stopped until a later reopen or its drop. When the lookup or the access
//! check failed, no session began: the serial, the device and the
//! unplugged flag stay the old session's; a remembered interruption is
//! cleared, since the stopped session is not interrupted.
//!
//! No precedent coalesces reopen requests; the nearest shapes are
//! libwebrtc's one-retry latch (`RTCCameraVideoCapturer.m` L404-431) and
//! Firefox's single pending permission request ("If we are already
//! waiting ... don't start a new request", `widget/cocoa/nsCocoaUtils.mm`
//! L1466-1520, `RequestCapturePermission`, at mozilla-firefox/firefox
//! 229b0fe).

use std::panic::{AssertUnwindSafe, catch_unwind};
#[cfg(test)]
use std::sync::OnceLock;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::atomic::{AtomicBool, AtomicU8};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use garim_core::{CaptureErrorKind, CaptureTime, StageError};
use objc2::rc::{Retained, autoreleasepool};
use objc2_av_foundation::AVCaptureDevice;

use super::delegate::{Shared, capture_now};
use super::session::SessionParts;
use crate::capture::{ActiveFormat, CaptureRequest, ReopenCause, Reopener, WhenGone};

/// A device a lookup found, with its unique id.
pub(crate) struct Found {
    pub(crate) device: Retained<AVCaptureDevice>,
    pub(crate) id: String,
}

/// Looks a device up for a session: by `id`, and for some causes by a
/// fallback. `Ok(None)` when none is found. A plain function pointer: the
/// product's needs no state, and the tests' finds nothing or records.
pub(crate) type Find = fn(&str, ReopenCause) -> Result<Option<Found>, StageError>;

/// Whether a reopen asked for `cause` acts. Never while frames arrive
/// (`delivering`). Never while a reopen that acted is inside its warm-up
/// with no answer (`warming`), so a session still starting is not torn
/// down, unless its device is known to be gone. During an interruption
/// only the user's, or one for a device known to be gone: AVFoundation
/// restarts an interrupted session by itself (`AVCaptureSession.h`,
/// `AVCaptureSessionWasInterruptedNotification` and
/// `AVCaptureSessionInterruptionEndedNotification`, MacOSX 27.0 SDK), but
/// whether macOS posts the end is not shown (libwebrtc registers its
/// interruption handlers on iOS only: `sdk/objc/components/capturer/
/// RTCCameraVideoCapturer.m` L84-101 at webrtc db2fab0), so a remembered
/// interruption must not block a device that is known to be gone.
pub(crate) fn reopen_acts(
    cause: ReopenCause,
    delivering: bool,
    interrupted: bool,
    disconnected: bool,
    warming: bool,
) -> bool {
    !delivering
        && (!warming || disconnected)
        && (cause == ReopenCause::User || !interrupted || disconnected)
}

/// The cause a pass for `cause` asks the find with. The find opens the
/// camera a start would open only when asked as the user's
/// (`find_camera`), so under [`WhenGone::NotFound`] the user's pass asks as
/// a device's: the same id, and nothing else. Whether the pass acts is
/// decided before this, with its own cause ([`reopen_acts`]).
pub(crate) fn find_cause(cause: ReopenCause, when_gone: WhenGone) -> ReopenCause {
    match (cause, when_gone) {
        (ReopenCause::User, WhenGone::NotFound) => ReopenCause::Device,
        _ => cause,
    }
}

/// How long after a reopen's session began (`startRunning` returned) "no
/// frame and no error yet" still counts as starting. The cameras measured
/// on 2026-12-02 took 0.13 to 0.82 s to their first frame (`garim-app`'s
/// `source.rs`); one day's measurement, to be re-measured by hand with
/// the maintainer's cameras (hands-on). Precedents: libwebrtc on Android counts from the
/// session being ready and, after 4000 ms with no frame, logs the camera
/// as frozen and reports it to the application, without restarting it
/// (`CAMERA_FREEZE_REPORT_TIMOUT_MS`,
/// `sdk/android/api/org/webrtc/CameraVideoCapturer.java` L112 at webrtc
/// db2fab0); Blink's frame monitor waits 100 frame intervals for a first
/// frame, 3.33 s at its default 30 fps, then marks the track muted
/// (`third_party/blink/renderer/modules/mediastream/video_track_adapter.cc`
/// L58 at chromium be84007; disabled by default at that commit). Chromium
/// on Linux disagrees: it restarts the stream after one 1000 ms poll
/// timeout and reports an error after ten in a row
/// (`media/capture/video/linux/v4l2_capture_delegate.cc` L67-69 at
/// chromium be84007); 1 s sits too close to the 0.82 s measured, so a
/// slow camera would be torn down while starting. OBS on Linux waits 5
/// frame periods by default, then logs, and restarts only when the user
/// turned that on (`plugins/linux-v4l2/v4l2-input.c` L199-231, defaults
/// L304-305, at obs-studio 6b65810). Chromium on macOS, on the same API,
/// disagrees the other way: its stall check does nothing until a first
/// frame has arrived ("If we haven't received any frames yet, don't do
/// anything", `media/capture/video/apple/
/// video_capture_device_avfoundation.mm` L1026-1028 at chromium be84007),
/// so it sets no bound before the first frame. OBS on macOS and Windows,
/// libwebrtc on desktop, Firefox and GStreamer set no bound either, which
/// here would leave the camera reading as reopening for ever.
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

/// The cause of `rank`, `None` for 0 or an unknown rank.
pub(crate) fn cause_of(rank: u8) -> Option<ReopenCause> {
    match rank {
        1 => Some(ReopenCause::Permission),
        2 => Some(ReopenCause::Device),
        3 => Some(ReopenCause::User),
        _ => None,
    }
}

/// What a camera holds that only one thread may touch at a time.
pub(crate) struct State {
    /// `None` once the camera has closed.
    pub(crate) parts: Option<SessionParts>,
    /// The device the session was last started with, kept so the address
    /// the timeout hook compares names a live instance; `None` only in
    /// tests, which have no device.
    pub(crate) device: Option<Retained<AVCaptureDevice>>,
    pub(crate) request: CaptureRequest,
    pub(crate) requested_code: [u8; 4],
    pub(crate) active: ActiveFormat,
}

// SAFETY: the session, its input, output, delegate and observers, and the
// device are reached only through `Inner::state`'s lock, so by one thread
// at a time: the owner's `camera_diagnostics` and `Drop`, and the reopen
// block on the camera's serial queue. Apple asks for session calls on a
// serial queue other than the main one (`AVCaptureSession.h`,
// `startRunning`); nothing here is bound to the thread that made it. The
// capture queue and the notification blocks reach only `Arc<Shared>`.
unsafe impl Send for State {}

/// The camera's state and its reopen queue, shared by the owner's handle
/// and, weakly, by every reopen handle. Has no `Drop` of its own: the
/// session is torn down by [`Inner::close`], never here, so the last
/// reference may drop on the reopen queue itself.
pub(crate) struct Inner {
    pub(crate) state: Mutex<State>,
    /// Set first thing in the close; a request or a queued reopen that
    /// sees it does nothing.
    pub(crate) closed: AtomicBool,
    /// The strongest cause asked and not yet cleared ([`rank`]); 0 is
    /// none. Not 0 from a request until a block clears it: the one that
    /// serves it, or one it joined.
    cause: AtomicU8,
    /// "me.netwalk.garim.reopen", serial, private to this camera.
    pub(crate) queue: DispatchRetained<DispatchQueue>,
    pub(crate) shared: Arc<Shared>,
    /// Called in a reopen right after its `closed` check, under the lock.
    #[cfg(test)]
    pub(crate) pause: OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Called on the reopen queue by every block that ran a pass, just
    /// before it clears `cause` (after the block's one read of it).
    #[cfg(test)]
    pub(crate) before_clear: OnceLock<Box<dyn Fn() + Send + Sync>>,
}

impl Inner {
    pub(crate) fn new(state: State, shared: Arc<Shared>) -> Arc<Inner> {
        Arc::new(Inner {
            state: Mutex::new(state),
            closed: AtomicBool::new(false),
            cause: AtomicU8::new(0),
            queue: DispatchQueue::new("me.netwalk.garim.reopen", DispatchQueueAttr::SERIAL),
            shared,
            #[cfg(test)]
            pause: OnceLock::new(),
            #[cfg(test)]
            before_clear: OnceLock::new(),
        })
    }

    /// The state's lock. A reopen that panicked poisons it; the parts are
    /// then still consistent enough to tear down (`tear_down` is safe to
    /// repeat and undoes whatever the fields record), so it is recovered.
    pub(crate) fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Closes the camera: from the first step on, every request does
    /// nothing; then waits for a reopen that is running (a queued one runs,
    /// finds `closed` and returns); then tears the session down, which
    /// closes every mailbox and releases the one-camera guard. A reopen
    /// checks `closed` under the lock, so none can start a session after
    /// the wait returns. Must not run on the reopen queue. Never panics.
    pub(crate) fn close(&self) {
        self.closed.store(true, SeqCst);
        self.queue.exec_sync(|| {});
        let parts = self.lock().parts.take();
        drop(parts);
    }

    /// One block's body, on the reopen queue: one read of `cause`, at most
    /// one pass for it, one clear. Nothing when the cause was cleared
    /// already (an earlier block served it). A pass that acted clears every
    /// request made meanwhile, so a fresh session is never torn down by a
    /// request made while it started; a pass that did nothing clears only
    /// the cause it read, so a stronger one asked since stays for the block
    /// queued behind this one. The clear is the last statement.
    fn run_reopen(&self) {
        let asked = self.cause.load(SeqCst);
        let Some(cause) = cause_of(asked) else {
            return;
        };
        let acted = self.reopen_once(cause);
        #[cfg(test)]
        if let Some(hook) = self.before_clear.get() {
            hook();
        }
        if acted {
            self.cause.store(0, SeqCst);
        } else {
            let _ = self.cause.compare_exchange(asked, 0, SeqCst, SeqCst);
        }
    }

    /// One pass for `cause`: nothing once closed, else the rule decides.
    /// Returns whether it acted.
    fn reopen_once(&self, cause: ReopenCause) -> bool {
        let mut state = self.lock();
        if self.closed.load(SeqCst) {
            return false;
        }
        #[cfg(test)]
        if let Some(pause) = self.pause.get() {
            pause();
        }
        if state.parts.is_none() {
            return false;
        }
        // `interrupted` before `delivering`: a frame arriving between the
        // two reads then shows as delivering, so a stream that has just
        // come back is never reopened.
        let interrupted = self.shared.interrupted();
        let delivering = self.shared.delivering();
        let disconnected = self.shared.disconnected.load(SeqCst);
        // Only the acted half: this run is itself the request.
        let warming = self.shared.acted_unanswered(capture_now());
        if !reopen_acts(cause, delivering, interrupted, disconnected, warming) {
            tracing::debug!(?cause, delivering, interrupted, "reopen not needed");
            return false;
        }
        self.act(&mut state, cause);
        true
    }

    /// The reopen itself, in the module's order.
    fn act(&self, state: &mut State, cause: ReopenCause) {
        let State {
            parts: Some(parts),
            device,
            request,
            requested_code,
            active,
        } = state
        else {
            return;
        };
        parts.stop_session();
        let baseline = self.shared.reset_and_count();
        match self.restart(parts, device, *request, cause) {
            Ok((code, format)) => {
                // Before the block clears `cause`, so a reader never sees
                // neither half in the middle of a reopen.
                self.shared.note_acted(baseline, capture_now());
                (*requested_code, *active) = (code, format);
                tracing::info!(?cause, "camera reopened");
            }
            Err(error) => {
                parts.stop_session();
                // A stopped session is not interrupted, and with its
                // observers gone neither the interruption's end nor a frame
                // could clear the flag: left set, it would refuse every
                // later device or permission reopen.
                self.shared.note_interruption_ended();
                self.shared.fail(error);
                tracing::info!(?cause, error = ?error.stage, "camera reopen failed");
            }
        }
    }

    /// Looks the device up from the session's id and checks access, then
    /// begins the new session's state with the device found (its id and
    /// instance together, so a silence check never pairs the new id with
    /// the old instance), then starts. When the lookup or the access check
    /// fails no session begins: the serial, the device and the unplugged
    /// flag stay the old session's (an unplugged device stays
    /// `disconnected`); the caller clears a remembered interruption; the
    /// mark was set by the reset and is set again by the caller's `fail`.
    fn restart(
        &self,
        parts: &mut SessionParts,
        device: &mut Option<Retained<AVCaptureDevice>>,
        request: CaptureRequest,
        cause: ReopenCause,
    ) -> Result<([u8; 4], ActiveFormat), StageError> {
        let (id, _) = self.shared.device();
        let found = self
            .look_up(&id, cause, request.when_gone)?
            .ok_or(StageError::capture(CaptureErrorKind::NotFound))?;
        super::check_permission()?;
        self.shared
            .begin_session(&found.id, Retained::as_ptr(&found.device).addr());
        let started = device.insert(found.device);
        super::start_device(parts, started, request)
    }

    /// The lookup for a pass that acts for `cause`, asked with
    /// [`find_cause`]. Under [`WhenGone::NotFound`] the find is asked once,
    /// never as the user's, so no other camera is opened whoever joined.
    /// Under [`WhenGone::OpenDefault`], when it finds nothing
    /// and a user's request joined this pass before the lookup answered,
    /// it is asked once more as the user's, which may fall back to the
    /// camera a start would open: the user did ask (as `windows/owner.rs`
    /// `rebuild` reads the merged cause after its listing). The merged
    /// cause (`self.cause`) is read after the first lookup answered, so a
    /// request made while it ran counts; during a pass it is at least the
    /// pass's own rank and only the block lowers it, after the pass.
    /// `closed` is read after the merged cause: a drop whose first step
    /// came before that read is seen, and no second lookup is made for it.
    /// An error is returned as it is.
    fn look_up(
        &self,
        id: &str,
        cause: ReopenCause,
        when_gone: WhenGone,
    ) -> Result<Option<Found>, StageError> {
        let found = (self.shared.find)(id, find_cause(cause, when_gone))?;
        if found.is_some()
            || when_gone == WhenGone::NotFound
            || cause == ReopenCause::User
            || self.cause.load(SeqCst) != rank(ReopenCause::User)
            || self.closed.load(SeqCst)
        {
            return Ok(found);
        }
        tracing::debug!(?cause, "a user's request joined; looking up as the user's");
        (self.shared.find)(id, ReopenCause::User)
    }
}

/// The halves [`crate::Capture::reopener`] returns for `inner`. Both hold
/// `inner` weakly, so they never keep the camera's device open.
pub(crate) fn handle(inner: &Arc<Inner>) -> Reopener {
    let weak = Arc::downgrade(inner);
    let read = Weak::clone(&weak);
    Reopener {
        ask: Box::new(move |cause| request(&weak, cause)),
        reopening: Arc::new(move || read.upgrade().is_some_and(|inner| inner.reopening())),
    }
}

impl Inner {
    /// The fact of [`Reopener::reopening`]: a cause is asked and not yet
    /// cleared, or a reopen acted and is unanswered. `cause` is read before
    /// the acted half: `act` records that half before its block clears
    /// `cause`. Takes no lock a reopen block holds (never `state`).
    fn reopening(&self) -> bool {
        !self.closed.load(SeqCst)
            && (self.cause.load(SeqCst) != 0 || self.shared.acted_unanswered(capture_now()))
    }
}

/// Remembers `cause` and queues one small block on the reopen queue; a
/// block that finds the cause cleared does nothing. Callers ask rarely (a
/// user's press, a device arrival, a permission answer; the keeper asks
/// once per retry count that grew). Never blocks: `dispatch_async`
/// returns at once.
fn request(weak: &Weak<Inner>, cause: ReopenCause) {
    let Some(inner) = weak.upgrade() else {
        return;
    };
    if inner.closed.load(SeqCst) {
        return;
    }
    inner.cause.fetch_max(rank(cause), SeqCst);
    let weak = Weak::clone(weak);
    inner.queue.exec_async(move || {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        // A panic must not unwind into libdispatch; it fails the receivers
        // with `capture(Other)` instead and clears the request, which the
        // panicking block did not reach.
        autoreleasepool(|_| {
            if catch_unwind(AssertUnwindSafe(|| inner.run_reopen())).is_err() {
                inner
                    .shared
                    .fail(StageError::capture(CaptureErrorKind::Other));
                inner.cause.store(0, SeqCst);
            }
        });
    });
}
