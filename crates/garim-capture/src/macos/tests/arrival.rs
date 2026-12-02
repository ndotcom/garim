// SPDX-License-Identifier: GPL-3.0-or-later
//! The arrival observer without a device: the reading of a notification,
//! the type-and-id rule, the registration, and the dispatch to the
//! callback. No test can make an arrival pass the rule (none has a
//! device), so the global counters' `passed` never moves under any test
//! and the tests may share them across threads.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2_av_foundation::AVCaptureDeviceWasConnectedNotification;
use objc2_foundation::{NSNotification, NSNotificationCenter};

use super::super::AvFoundation;
use super::super::arrival::{self, Slot, arrival_of, counts, dispatch, on_note};
use super::log_count::count_warnings;
use crate::capture::Capture;

/// Garim Camera's unique id (`choose`'s constant).
const GARIM: &str = "E07B98A7-01D7-4DD2-9B3D-FA5FB5F04A76";
const WEBCAM: &str = "0x8020000005ac8514";

fn connected(object: Option<&AnyObject>) -> Retained<NSNotification> {
    // SAFETY: AVFoundation's constant string.
    let name = unsafe { AVCaptureDeviceWasConnectedNotification };
    // SAFETY: a class method with a live name and an object or nil.
    unsafe { NSNotification::notificationWithName_object(name, object) }
}

#[test]
fn a_notification_whose_object_is_not_a_device_is_not_an_arrival() {
    let object = NSObject::new();
    assert!(!arrival_of(&connected(Some(&object))));
}

#[test]
fn a_notification_without_an_object_is_not_an_arrival() {
    assert!(!arrival_of(&connected(None)));
}

#[test]
fn a_garim_camera_arrival_is_not_an_event() {
    assert!(super::super::choose::is_garim_camera(GARIM));
    assert!(!counts(true, true, GARIM));
}

#[test]
fn a_device_type_the_listing_leaves_out_is_not_an_event() {
    assert!(!counts(false, true, WEBCAM));
    // A listed type without video (a muxed device's other face) neither.
    assert!(!counts(true, false, WEBCAM));
}

#[test]
fn a_listed_camera_arrival_is_an_event() {
    assert!(counts(true, true, WEBCAM));
}

#[test]
fn the_observer_sees_the_notification_by_its_name() {
    arrival::register_once();
    let (seen, passed) = (arrival::seen(), arrival::passed());
    let object = NSObject::new();
    // SAFETY: AVFoundation's constant string.
    let name = unsafe { AVCaptureDeviceWasConnectedNotification };
    // SAFETY: a live name and object; observers of this name read the
    // object only through a checked downcast.
    unsafe {
        NSNotificationCenter::defaultCenter().postNotificationName_object(name, Some(&object))
    };
    // Other tests may post too: at least this one was seen.
    assert!(arrival::seen() > seen, "the observer saw nothing");
    assert_eq!(arrival::passed(), passed, "a non-device passed the rule");
}

#[test]
fn the_observer_is_registered_once() {
    AvFoundation.on_arrival(Box::new(|| {}));
    AvFoundation.on_arrival(Box::new(|| {}));
    arrival::register_once();
    assert_eq!(arrival::registrations(), 1);
}

/// A callback that counts its calls into `calls`.
fn counting(calls: &Arc<AtomicU64>) -> Arc<dyn Fn() + Send + Sync> {
    let calls = Arc::clone(calls);
    Arc::new(move || {
        calls.fetch_add(1, Ordering::SeqCst);
    })
}

#[test]
fn a_later_callback_replaces_the_earlier() {
    let slot = Slot::new();
    let (first, second) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    slot.set(counting(&first));
    slot.set(counting(&second));
    dispatch(&slot, true);
    assert_eq!(first.load(Ordering::SeqCst), 0);
    assert_eq!(second.load(Ordering::SeqCst), 1);
    // A notification that is not an arrival calls nothing.
    dispatch(&slot, false);
    assert_eq!(second.load(Ordering::SeqCst), 1);
}

/// A reading that lets every note pass. Used only with a slot of the
/// test's own: [`on_note`] leaves the global counters alone.
fn passes(_: &NSNotification) -> bool {
    true
}

fn panics(_: &NSNotification) -> bool {
    panic!("planted in the reading")
}

#[test]
fn a_panicking_callback_goes_no_further() {
    let slot = Slot::new();
    slot.set(Arc::new(|| panic!("planted")));
    let note = connected(None);
    let (answers, warnings) =
        count_warnings(|| [on_note(&note, &slot, passes), on_note(&note, &slot, passes)]);
    assert_eq!(answers, [None, None]);
    assert_eq!(warnings, 2, "one warning per panic");
    // The slot's lock was released before the call: it is not poisoned
    // and takes a new callback.
    let calls = Arc::new(AtomicU64::new(0));
    slot.set(counting(&calls));
    assert_eq!(on_note(&note, &slot, passes), Some(true));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_panicking_reading_goes_no_further() {
    let slot = Slot::new();
    let calls = Arc::new(AtomicU64::new(0));
    slot.set(counting(&calls));
    let (answer, warnings) = count_warnings(|| on_note(&connected(None), &slot, panics));
    assert_eq!(answer, None);
    assert_eq!(warnings, 1);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn the_body_reads_with_the_real_rule_without_a_device() {
    let slot = Slot::new();
    let calls = Arc::new(AtomicU64::new(0));
    slot.set(counting(&calls));
    let object = NSObject::new();
    assert_eq!(
        on_note(&connected(Some(&object)), &slot, arrival_of),
        Some(false)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn no_callback_means_nothing_happens() {
    let ((), warnings) = count_warnings(|| dispatch(&Slot::new(), true));
    assert_eq!(warnings, 0);
}
