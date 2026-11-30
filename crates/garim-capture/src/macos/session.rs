// SPDX-License-Identifier: GPL-3.0-or-later
//! What an open camera holds and how it is let go: the one-camera guard,
//! the session's parts with the one tear-down that a failed `open` and
//! `Drop` share, the notification observers, and the timeout hook.

use std::panic::AssertUnwindSafe;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::Ordering::{Relaxed, SeqCst};
use std::sync::atomic::{AtomicBool, AtomicU64};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use garim_core::{CaptureErrorKind, StageError};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_av_foundation::{
    AVCaptureDevice, AVCaptureDeviceInput, AVCaptureDeviceWasDisconnectedNotification,
    AVCaptureSession, AVCaptureSessionErrorKey, AVCaptureSessionRuntimeErrorNotification,
    AVCaptureSessionWasInterruptedNotification, AVCaptureVideoDataOutput,
};
use objc2_foundation::{
    NSError, NSNotification, NSNotificationCenter, NSNotificationName, NSString,
};

use super::choose::{is_garim_camera, kind_for_code};
use super::delegate::{SampleDelegate, Shared, capture_now, guarded};
use crate::handoff::TimeoutHook;

/// Set while a camera of this process is open (one camera per process).
static OPEN: AtomicBool = AtomicBool::new(false);

/// Holds the process's one open camera; dropping it lets the next open in.
pub(crate) struct OpenGuard(());

impl OpenGuard {
    /// Fails with `capture(Busy)` while another camera of this process is
    /// open: switching devices is drop, then open.
    pub(crate) fn acquire() -> Result<OpenGuard, StageError> {
        OPEN.compare_exchange(false, true, SeqCst, SeqCst)
            .map(|_| OpenGuard(()))
            .map_err(|_| StageError::capture(CaptureErrorKind::Busy))
    }
}

impl Drop for OpenGuard {
    fn drop(&mut self) {
        OPEN.store(false, SeqCst);
    }
}

/// An observer registration, removed in [`SessionParts::tear_down`].
pub(crate) type Observer = Retained<ProtocolObject<dyn NSObjectProtocol>>;

/// The output whose sample-buffer delegate was set, the delegate, and the
/// private serial queue it is called on.
pub(crate) struct DelegateSet {
    pub(crate) output: Retained<AVCaptureVideoDataOutput>,
    /// Held, not read, outside tests: it keeps the delegate and its
    /// `Shared` alive until the queue has been drained.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "owned until the drain in `clear_delegate`")
    )]
    pub(crate) delegate: Retained<SampleDelegate>,
    pub(crate) queue: DispatchRetained<DispatchQueue>,
}

/// What `open` has built so far. Each field is updated right after the
/// call that changes that state, so the tear-down undoes exactly what was
/// done, however far `open` got. Dropping it tears it down, so every exit
/// from `open`, a panic included, stops the session.
pub(crate) struct SessionParts {
    pub(crate) session: Retained<AVCaptureSession>,
    pub(crate) shared: Arc<Shared>,
    /// Between `beginConfiguration` and `commitConfiguration`.
    pub(crate) configuring: bool,
    /// The device, while `lockForConfiguration` holds it.
    pub(crate) locked_device: Option<Retained<AVCaptureDevice>>,
    /// The input, once added to the session.
    pub(crate) input: Option<Retained<AVCaptureDeviceInput>>,
    /// The output, once added to the session.
    pub(crate) output: Option<Retained<AVCaptureVideoDataOutput>>,
    pub(crate) delegate: Option<DelegateSet>,
    pub(crate) observers: Vec<Observer>,
    /// After `startRunning`.
    pub(crate) running: bool,
    /// Objective-C exceptions caught by tear-downs; logged, read by tests.
    pub(crate) caught: u32,
    pub(crate) open_guard: Option<OpenGuard>,
}

impl SessionParts {
    pub(crate) fn new(
        session: Retained<AVCaptureSession>,
        shared: Arc<Shared>,
        open_guard: Option<OpenGuard>,
    ) -> Self {
        SessionParts {
            session,
            shared,
            configuring: false,
            locked_device: None,
            input: None,
            output: None,
            delegate: None,
            observers: Vec::new(),
            running: false,
            caught: 0,
            open_guard,
        }
    }

    /// Runs one AVFoundation call that may throw; a caught exception is
    /// counted and the tear-down goes on.
    fn attempt(&mut self, call: impl FnOnce()) {
        if objc2::exception::catch(AssertUnwindSafe(call)).is_err() {
            self.caught = self.caught.saturating_add(1);
        }
    }

    /// Undoes `open` in an order that never throws: unlock the device and
    /// commit before `stopRunning`, which throws inside a configuration
    /// (`AVCaptureSession.h`); then the observers; then the delegate,
    /// cleared and its queue drained; then the publisher, taken under its
    /// lock and dropped outside it, which closes every mailbox and wakes
    /// every receiver; then the input and output, and the one-camera
    /// guard. Safe to call twice. Never panics.
    pub(crate) fn tear_down(&mut self) {
        if let Some(device) = self.locked_device.take() {
            // SAFETY: `device` is live and was locked by this `open`.
            self.attempt(|| unsafe { device.unlockForConfiguration() });
        }
        if std::mem::take(&mut self.configuring) {
            let session = self.session.clone();
            // SAFETY: the session is live and inside a configuration.
            self.attempt(|| unsafe { session.commitConfiguration() });
        }
        if std::mem::take(&mut self.running) {
            let session = self.session.clone();
            // SAFETY: the session is live, running and not configuring.
            self.attempt(|| unsafe { session.stopRunning() });
        }
        self.remove_observers();
        self.clear_delegate();
        let publisher = self.shared.publisher().take();
        drop(publisher);
        let late = self.shared.late.load(Relaxed);
        tracing::debug!(late, "capture session stopped");
        self.remove_input_and_output();
        self.open_guard = None;
        if self.caught > 0 {
            tracing::warn!(caught = self.caught, "exceptions while closing the camera");
        }
    }

    /// Clears the output's delegate, then waits for a callback already
    /// running on the capture queue to return before the delegate (and the
    /// `Shared` it holds) can be released.
    ///
    /// Apple's header (`AVCaptureVideoDataOutput.h`,
    /// `setSampleBufferDelegate:queue:`) does not say whether the output
    /// keeps the delegate alive during a call, or whether a call can still
    /// be running when the setter returns. The precedents do not settle it
    /// either: Chromium never clears the delegate and relies on a
    /// synchronous `stopRunning` and a receiver cleared under its `_lock`
    /// (`video_capture_device_avfoundation.mm`, `dealloc` and
    /// `setFrameReceiver:`); OBS (`OBSAVCapture.m`, `stopCaptureSession`)
    /// and the `cameras` crate (`session.rs`, `Drop`) only stop the session.
    /// None drains. An empty synchronous block on the serial queue runs
    /// after every block queued before it, so when it returns no callback
    /// is running. It cannot deadlock: the queue is private to this camera
    /// and tear-down never runs on it (the delegate holds only `Shared`,
    /// never the camera), and no lock is held here.
    fn clear_delegate(&mut self) {
        let Some(set) = self.delegate.take() else {
            return;
        };
        let output = set.output.clone();
        // SAFETY: a nil queue is allowed with a nil delegate
        // (`AVCaptureVideoDataOutput.h`); the session has stopped.
        self.attempt(|| unsafe { output.setSampleBufferDelegate_queue(None, None) });
        set.queue.exec_sync(|| {});
        drop(set);
    }

    fn remove_observers(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for observer in std::mem::take(&mut self.observers) {
            // SAFETY: `observer` was returned by `addObserverForName…` on
            // this centre and is removed once.
            self.attempt(|| unsafe { center.removeObserver(observer.as_ref()) });
        }
    }

    fn remove_input_and_output(&mut self) {
        let (input, output) = (self.input.take(), self.output.take());
        if input.is_none() && output.is_none() {
            return;
        }
        let session = self.session.clone();
        // SAFETY: the session is live and stopped; each input and output
        // removed was added to it by this `open`.
        self.attempt(|| unsafe {
            session.beginConfiguration();
            if let Some(output) = &output {
                session.removeOutput(output);
            }
            if let Some(input) = &input {
                session.removeInput(input);
            }
            session.commitConfiguration();
        });
    }
}

impl Drop for SessionParts {
    fn drop(&mut self) {
        autoreleasepool(|_| self.tear_down());
    }
}

/// The `AVFoundationErrorDomain` code inside a runtime-error notification.
fn error_code(notification: &NSNotification) -> Option<isize> {
    let info = notification.userInfo()?;
    // SAFETY: the key is AVFoundation's constant string.
    let key: &AnyObject = unsafe { AVCaptureSessionErrorKey };
    let error = info.objectForKey(key)?.downcast::<NSError>().ok()?;
    Some(error.code())
}

/// Registers `on_note` for `name` posted by `object`. With no queue the
/// block runs on the posting thread, without waiting for a run loop.
fn add_observer(
    name: &NSNotificationName,
    object: &AnyObject,
    shared: &Arc<Shared>,
    on_note: fn(&Shared, &NSNotification),
) -> Observer {
    let shared = Arc::clone(shared);
    let block = RcBlock::new(move |note: NonNull<NSNotification>| {
        // SAFETY: the centre passes a live notification for the call.
        let note = unsafe { note.as_ref() };
        guarded(&shared, || on_note(&shared, note));
    });
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the block captures only an `Arc<Shared>`, which is `Send +
    // Sync`, and the queue is nil, so it may run on any posting thread.
    unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(name), Some(object), None, &block)
    }
}

fn on_runtime_error(shared: &Shared, note: &NSNotification) {
    let kind = error_code(note).map_or(CaptureErrorKind::Other, kind_for_code);
    shared.fail(StageError::capture(kind));
}

fn on_interrupted(shared: &Shared, _: &NSNotification) {
    shared.fail(StageError::capture(CaptureErrorKind::Busy));
}

fn on_disconnected(shared: &Shared, _: &NSNotification) {
    shared.disconnected.store(true, Relaxed);
    shared.fail(StageError::capture(CaptureErrorKind::NotFound));
}

/// The observers of `session` (runtime error, interruption) and of
/// `device` (unplugged). An interruption's end needs none: the session
/// restarts by itself and the next frame starts a new generation.
pub(crate) fn observe(
    session: &AVCaptureSession,
    device: Option<&AnyObject>,
    shared: &Arc<Shared>,
) -> Vec<Observer> {
    // SAFETY: the names are AVFoundation's constant strings.
    let (error, interrupted, unplugged) = unsafe {
        (
            AVCaptureSessionRuntimeErrorNotification,
            AVCaptureSessionWasInterruptedNotification,
            AVCaptureDeviceWasDisconnectedNotification,
        )
    };
    let mut observers = vec![
        add_observer(error, session, shared, on_runtime_error),
        add_observer(interrupted, session, shared, on_interrupted),
    ];
    if let Some(device) = device {
        observers.push(add_observer(unplugged, device, shared, on_disconnected));
    }
    observers
}

/// Makes the sample delegate and its private serial queue (the header
/// requires a serial queue for frames in order) and sets them on `output`.
pub(crate) fn set_delegate(
    output: &Retained<AVCaptureVideoDataOutput>,
    shared: &Arc<Shared>,
) -> DelegateSet {
    let delegate = SampleDelegate::new(Arc::clone(shared));
    let queue = DispatchQueue::new("me.netwalk.garim.capture", DispatchQueueAttr::SERIAL);
    // SAFETY: a setter on a live output with a live delegate and a serial
    // queue; the output retains the queue.
    unsafe {
        output.setSampleBufferDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(&queue),
        );
    }
    DelegateSet {
        output: output.clone(),
        delegate,
        queue,
    }
}

/// The device with `id`, unless it is unknown or Garim Camera.
pub(crate) fn find_device(id: &str) -> Option<Retained<AVCaptureDevice>> {
    if is_garim_camera(id) {
        return None;
    }
    // SAFETY: a plain class method taking a live string.
    unsafe { AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id)) }
}

/// Queries the device at most once a second across all receivers.
const QUERY_INTERVAL_MS: u64 = 1000;

/// The receivers' check of a silence: `NotFound` once the device was
/// reported unplugged, or when a query (at most one a second) finds no
/// device with `id`, a disconnected one, or another instance than the one
/// opened (`opened`, its address; a replugged device is a new instance,
/// `AVCaptureDevice.h` `connected`). Otherwise `None`, a plain timeout.
/// The query allocates an `NSString`, once per timeout, not per frame;
/// its cost and thread-safety are undocumented, hence the limit.
pub(crate) fn timeout_hook(
    id: String,
    opened: usize,
    disconnected: Arc<AtomicBool>,
) -> TimeoutHook {
    let last_query = AtomicU64::new(0);
    Arc::new(move || {
        let not_found = Some(StageError::capture(CaptureErrorKind::NotFound));
        if disconnected.load(Relaxed) {
            return not_found;
        }
        let now = u64::try_from(capture_now().as_duration().as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        let last = last_query.load(Relaxed);
        let due = last == 0 || now.saturating_sub(last) >= QUERY_INTERVAL_MS;
        if !due
            || last_query
                .compare_exchange(last, now, Relaxed, Relaxed)
                .is_err()
        {
            return None;
        }
        let present = autoreleasepool(|_| {
            find_device(&id).is_some_and(|device| {
                // SAFETY: a property getter on a live device.
                Retained::as_ptr(&device).addr() == opened && unsafe { device.isConnected() }
            })
        });
        if present {
            None
        } else {
            disconnected.store(true, Relaxed);
            not_found
        }
    })
}
