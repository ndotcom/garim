// SPDX-License-Identifier: GPL-3.0-or-later
//! Cameras that arrive ([`Capture::on_arrival`](crate::Capture::on_arrival)):
//! one observer of `AVCaptureDeviceWasConnectedNotification` for the
//! process, and the callback it wakes.
//!
//! The observer is added on the default centre with no object and no
//! queue, at the first `on_arrival`, and never removed: one process has one
//! keeper, and a callback that outlives it wakes nobody. OBS registers the
//! same notification on the default centre with no object
//! (`plugins/mac-avcapture/OBSAVCapture.m` L52-58 at obs-studio 6b65810),
//! and Chromium with no object and no queue
//! (`media/device_monitors/device_monitor_mac.mm` L212-230 at 345b502);
//! both run their handler on the posting thread, as this block does.
//! Chromium filters out devices without the media type it watches the same
//! way (`hasMediaType:`, L218).
//!
//! An arrival counts only if `list_devices` would list the device: its
//! type is one of [`listed_types`], it has video, and it is not Garim
//! Camera. So a device a start would not open wakes nobody.
//!
//! Assumption, not documented: Apple says only "Posted when a device
//! becomes available on the system" (`AVCaptureDevice.h` L23-31), nothing
//! on the posting thread, on a run loop, or on whether cameras present
//! when an observer is added are announced. Chromium enumerates present
//! devices itself rather than wait for notifications of them (L125-142),
//! which implies none are sent; this module assumes so, and the keeper
//! takes a retry for a present camera anyway. Whether the notification
//! reaches `garim-app`'s process, and on which thread, is checked by hand
//! with the debug line below (`camera arrived`, which names no device).
//!
//! The listing lets the discovery session pick devices by media type,
//! while this rule asks the device `hasMediaType:`; for a muxed device the
//! two could differ (checked by hand).
//!
//! Invariants: no device id or name is logged or kept; a panic anywhere in
//! the block's body (the reading, the log line, the callback) stops at
//! [`on_note`] with one warning; the block takes no lock while the
//! callback runs; a class question is never put to a device through
//! objc2's checked sends (`downcast`, `isKindOfClass`, `isMemberOfClass`,
//! `conformsToProtocol`) nor answered by walking `class()` and
//! `superclass()`: [`is_kind_of`] is the one place that asks.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use block2::RcBlock;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObjectProtocol, Sel};
use objc2::{ClassType, sel};
use objc2_av_foundation::{
    AVCaptureDevice, AVCaptureDeviceWasConnectedNotification, AVMediaTypeVideo,
};
use objc2_foundation::{NSNotification, NSNotificationCenter};

use super::choose::is_garim_camera;
use super::listed_types;
use crate::capture::OnArrival;

type Callback = Arc<dyn Fn() + Send + Sync>;

/// Where the callback is kept; the lock is never held while it runs.
pub(super) struct Slot(Mutex<Option<Callback>>);

impl Slot {
    pub(super) const fn new() -> Slot {
        Slot(Mutex::new(None))
    }

    /// Keeps `callback`, replacing an earlier one.
    pub(super) fn set(&self, callback: Callback) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(callback);
    }
}

/// The callback the system's block wakes.
static SLOT: Slot = Slot::new();
/// Notifications the observer saw, before the rule.
static SEEN: AtomicU64 = AtomicU64::new(0);
/// Notifications that passed the rule.
static PASSED: AtomicU64 = AtomicU64::new(0);
/// Observers added; at most one.
static REGISTRATIONS: AtomicU64 = AtomicU64::new(0);
static REGISTERED: OnceLock<()> = OnceLock::new();

/// Keeps `notify` and adds the process's observer if it is not there yet.
/// The callback is stored first, so no arrival after the registration
/// finds the slot empty.
pub(super) fn listen(notify: OnArrival) {
    SLOT.set(Arc::from(notify));
    register_once();
}

pub(super) fn register_once() {
    // The caller may be the keeper's thread, which has no pool of its own.
    REGISTERED.get_or_init(|| autoreleasepool(|_| register()));
}

fn register() {
    REGISTRATIONS.fetch_add(1, Relaxed);
    let block = RcBlock::new(|note: NonNull<NSNotification>| {
        SEEN.fetch_add(1, Relaxed);
        // SAFETY: the centre passes a live notification for the call.
        if on_note(unsafe { note.as_ref() }, &SLOT, arrival_of) == Some(true) {
            PASSED.fetch_add(1, Relaxed);
        }
    });
    // SAFETY: AVFoundation's constant string.
    let name = unsafe { AVCaptureDeviceWasConnectedNotification };
    // SAFETY: a live name and block; the block captures nothing and
    // reaches only `Sync` statics, so it may run on any posting thread
    // (the queue is nil).
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(name),
            None,
            None,
            &block,
        )
    };
    // The token is only for removal, which never happens; forgetting it
    // keeps the registration whatever the centre does with its own
    // reference.
    std::mem::forget(observer);
}

/// The block's body: reads `note` with `read`, logs whether it passed,
/// and wakes `slot`'s callback when it did, all inside one
/// `catch_unwind`, because the block is called by Foundation and nothing
/// may unwind into its frame. Returns whether the note passed; `None`
/// after a panic, which is logged as one warning and goes no further.
pub(super) fn on_note(
    note: &NSNotification,
    slot: &Slot,
    read: fn(&NSNotification) -> bool,
) -> Option<bool> {
    let body = catch_unwind(AssertUnwindSafe(|| {
        let passed = read(note);
        tracing::debug!(passed, "camera arrived");
        dispatch(slot, passed);
        passed
    }));
    if body.is_err() {
        tracing::warn!("the camera-arrival observer panicked");
    }
    body.ok()
}

/// Calls the slot's callback when `arrival` holds, with the lock
/// released. A panic of the callback unwinds to [`on_note`].
pub(super) fn dispatch(slot: &Slot, arrival: bool) {
    if !arrival {
        return;
    }
    let callback = slot
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let Some(callback) = callback else {
        return;
    };
    callback();
}

/// Whether `note` announces a camera that `list_devices` would list:
/// its object is an `AVCaptureDevice` whose type is listed, with video,
/// that is not Garim Camera. Anything else is not an arrival.
pub(super) fn arrival_of(note: &NSNotification) -> bool {
    let Some(object) = note.object() else {
        return false;
    };
    if !is_capture_device(&object) {
        return false;
    }
    // SAFETY: the object answered that it is an `AVCaptureDevice`.
    let device = unsafe { Retained::cast_unchecked::<AVCaptureDevice>(object) };
    // SAFETY: a getter on a live device.
    let device_type = unsafe { device.deviceType() };
    let listed = listed_types()
        .iter()
        .any(|listed| listed.isEqual(Some(&device_type)));
    // SAFETY: AVFoundation's constant string.
    let video = unsafe { AVMediaTypeVideo };
    // SAFETY: a method on a live device with a live media type.
    let has_video = video.is_some_and(|video| unsafe { device.hasMediaType(video) });
    // SAFETY: a getter on a live device.
    let id = unsafe { device.uniqueID() };
    counts(listed, has_video, &id.to_string())
}

/// Whether `object` says it is an `AVCaptureDevice`.
pub(super) fn is_capture_device(object: &AnyObject) -> bool {
    is_kind_of(object, AVCaptureDevice::class())
}

/// The object's own answer to `isKindOfClass:` for `class`, sent without
/// objc2's check of the method's type string. On macOS 26 a capture
/// device's class is not a subclass of `AVCaptureDevice`: it answers this
/// message itself, with the type string `b@:#`, which objc2 0.6.5 cannot
/// parse, so `downcast` panics in a build with debug assertions, and a
/// walk of the superclasses says no. When objc2's verifier parses such a
/// string, this can go back to `downcast`.
pub(super) fn is_kind_of(object: &AnyObject, class: &AnyClass) -> bool {
    type IsKindOfClass =
        unsafe extern "C-unwind" fn(*const AnyObject, Sel, *const AnyClass) -> Bool;
    // SAFETY: `objc_msgSend`, declared untyped, is called through the
    // prototype of the method it reaches, `BOOL (id, SEL, Class)`: every
    // object answers `isKindOfClass:` with it (objc2's own `downcast` sends
    // the same message with the same types), and `Bool` is the platform's
    // BOOL, returned in a register by plain `objc_msgSend`. The receiver
    // and the class are live for the call.
    let answer = unsafe {
        let send = std::mem::transmute::<unsafe extern "C-unwind" fn(), IsKindOfClass>(
            objc2::ffi::objc_msgSend,
        );
        send(object, sel!(isKindOfClass:), class)
    };
    answer.as_bool()
}

/// The rule, apart from reading the device: a listed type, with video,
/// not Garim Camera.
pub(super) fn counts(device_type_listed: bool, has_video: bool, id: &str) -> bool {
    device_type_listed && has_video && !is_garim_camera(id)
}

#[cfg(test)]
pub(super) fn seen() -> u64 {
    SEEN.load(Relaxed)
}

#[cfg(test)]
pub(super) fn passed() -> u64 {
    PASSED.load(Relaxed)
}

#[cfg(test)]
pub(super) fn registrations() -> u64 {
    REGISTRATIONS.load(Relaxed)
}
