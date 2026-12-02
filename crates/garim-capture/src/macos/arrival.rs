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
//! Invariants: no device id or name is logged or kept; a callback's panic
//! stops at [`dispatch`]; the block takes no lock while the callback runs.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use block2::RcBlock;
use objc2::runtime::NSObjectProtocol;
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
    REGISTERED.get_or_init(register);
}

fn register() {
    REGISTRATIONS.fetch_add(1, Relaxed);
    let block = RcBlock::new(|note: NonNull<NSNotification>| {
        SEEN.fetch_add(1, Relaxed);
        // SAFETY: the centre passes a live notification for the call.
        let passed = arrival_of(unsafe { note.as_ref() });
        tracing::debug!(passed, "camera arrived");
        if passed {
            PASSED.fetch_add(1, Relaxed);
        }
        dispatch(&SLOT, passed);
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

/// Calls the slot's callback when `arrival` holds, with the lock
/// released and inside `catch_unwind`: the block is called by the system,
/// so a panic is logged once per call and goes no further.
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
    if catch_unwind(AssertUnwindSafe(|| callback())).is_err() {
        tracing::warn!("the camera-arrival callback panicked");
    }
}

/// Whether `note` announces a camera that `list_devices` would list:
/// its object is an `AVCaptureDevice` whose type is listed, with video,
/// that is not Garim Camera. Anything else is not an arrival.
pub(super) fn arrival_of(note: &NSNotification) -> bool {
    let Some(device) = note
        .object()
        .and_then(|object| object.downcast::<AVCaptureDevice>().ok())
    else {
        return false;
    };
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
