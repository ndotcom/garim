// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader watch of macOS (ADR-0012, amendment of 2026-12-02): Garim
//! Camera's reader count kept current with no feed and no stream.
//!
//! Two private serial queues. Core Media I/O delivers the device-list
//! notification on `notify`, whose block only enqueues a look on `work`;
//! every look, the 5 s tick and the drop's clean-up run on `work`. So no
//! Core Media I/O call is ever made from inside a block Core Media I/O
//! delivered: whether a listener's removal waits for a block in flight is
//! not documented (`tests.rs`, header), and neither queue waits on the
//! other.
//!
//! Invariants: the count reads `Unknown` while Garim Camera is not
//! followed (absent, not alive, before the first look, after a panic), so
//! a count that cannot be read never opens the camera; after the watch is
//! dropped no look touches Core Media I/O or the count; no device name,
//! UID or id is logged.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2_core_media_io::{
    CMIOObjectAddPropertyListenerBlock, CMIOObjectPropertyAddress,
    CMIOObjectRemovePropertyListenerBlock, kCMIOHardwarePropertyDevices, kCMIOObjectSystemObject,
};

use super::GARIM_CAMERA_UID;
use super::device::{self, BACKSTOP, ListenerBlock, Listening, Watch};
use crate::camera::{ReaderCount, Signals};
use crate::reader_watch::ReaderWatch;

/// Looks Garim Camera up and starts following it, writing its count into
/// the signals given; `None` when there is nothing to follow. A seam: the
/// tests give their own.
pub(super) type Follow = Arc<dyn Fn(&Signals) -> Option<Following> + Send + Sync>;

/// This system's reader watch, always `Some` on macOS: it returns at once,
/// having made two queues and enqueued the first look; the lookup and the
/// listener registrations (the process's first Core Media I/O call, about
/// 57-174 ms, ADR-0023) run on the watch's own queue, never on the
/// caller's thread. Until that look has run, and whenever Garim Camera is
/// absent or not alive, [`ReaderWatch::readers`] is `Unknown`. A device-list
/// listener that cannot be registered is logged once and tried again every
/// 5 s; meanwhile the 5 s look still finds a device that appears.
pub fn system_reader_watch() -> Option<ReaderWatch> {
    Some(ReaderWatch::system(Supervisor::start(Arc::new(
        follow_garim_camera,
    ))))
}

/// What a [`ReaderWatch`] holds on macOS. Dropping it stops every look
/// and releases the listeners.
pub(crate) struct Supervisor {
    pub(super) shared: Arc<Shared>,
}

pub(super) struct Shared {
    /// The watch's own: never a transport's, whose stop writes `Unknown`.
    signals: Signals,
    /// A device is followed and was alive at the last look.
    present: AtomicBool,
    pub(super) closed: AtomicBool,
    /// The device-list listener, once registered. Its block holds an
    /// `Arc<Shared>`; the drop takes it out, which breaks that cycle.
    pub(super) devices: Mutex<Option<DeviceListListener>>,
    /// Touched only on `work`; the mutex makes `Shared` `Sync`.
    pub(super) current: Mutex<Option<Following>>,
    follow: Follow,
    pub(super) work: DispatchRetained<DispatchQueue>,
    notify: DispatchRetained<DispatchQueue>,
    /// A failed device-list registration was logged.
    registration_logged: AtomicBool,
}

/// A device being followed: its `Listening` keeps the count current, and
/// `alive` says whether the device is still listed and alive.
pub(super) struct Following {
    alive: Box<dyn Fn() -> bool + Send>,
    _listening: Listening,
}

// SAFETY: `Listening` is not `Send` only because `block2` cannot express
// a thread-safe block: its block captures only an `Arc<Watch>` (`Send +
// Sync`), Rust never calls it, and the block runtime's retain and release
// are atomic. Its queue is `Send + Sync`, the rest plain data. A
// `Following` is made, kept and dropped on `work` only, so moving it there
// from the closure that made it is sound.
unsafe impl Send for Following {}

impl Following {
    pub(super) fn new(alive: Box<dyn Fn() -> bool + Send>, listening: Listening) -> Following {
        Following {
            alive,
            _listening: listening,
        }
    }
}

/// Taken even when poisoned: a look that panicked holding the lock
/// leaves a slot to be cleared, not a lock that can never be taken again.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    pub(super) fn new(follow: Follow) -> Shared {
        Shared {
            signals: Signals::new(),
            present: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            devices: Mutex::new(None),
            current: Mutex::new(None),
            follow,
            work: DispatchQueue::new("me.netwalk.garim.vcam.reader-watch", None),
            notify: DispatchQueue::new("me.netwalk.garim.vcam.reader-watch.devices", None),
            registration_logged: AtomicBool::new(false),
        }
    }

    /// Runs on `work` only (tests aside). Called from dispatch blocks, which
    /// an unwind must not cross: a panic leaves nothing followed and the
    /// count `Unknown`, and the next look starts clean.
    pub(super) fn look(self: &Arc<Shared>) {
        if catch_unwind(AssertUnwindSafe(|| self.look_once())).is_err() {
            self.lose(lock(&self.current).take());
        }
    }

    fn look_once(self: &Arc<Shared>) {
        if self.closed.load(Ordering::Acquire) {
            return;
        }
        self.listen_to_the_device_list();
        let mut current = lock(&self.current);
        // The device itself is asked, not its watch: a device-list change
        // is then acted on in this look, whichever queue heard of it first.
        if current
            .as_ref()
            .is_some_and(|following| (following.alive)())
        {
            return;
        }
        // Dropped before `follow` runs, so the old `Listening` is closed
        // and cannot write over the new device's count.
        self.lose(current.take());
        *current = (self.follow)(&self.signals).filter(|following| (following.alive)());
        self.present.store(current.is_some(), Ordering::Release);
    }

    fn lose(&self, following: Option<Following>) {
        self.present.store(false, Ordering::Release);
        drop(following);
        self.signals.set_readers(ReaderCount::Unknown);
    }

    fn listen_to_the_device_list(self: &Arc<Shared>) {
        let mut devices = lock(&self.devices);
        if devices.is_some() {
            return;
        }
        match DeviceListListener::add(self) {
            Ok(listener) => *devices = Some(listener),
            Err(status) => {
                if !self.registration_logged.swap(true, Ordering::AcqRel) {
                    tracing::warn!(status, "the reader watch's device-list listener failed");
                }
            }
        }
    }
}

impl Supervisor {
    /// Enqueues the first look on `work` and starts the 5 s tick there;
    /// returns without waiting for either.
    pub(super) fn start(follow: Follow) -> Supervisor {
        let shared = Arc::new(Shared::new(follow));
        let first = Arc::clone(&shared);
        shared.work.exec_async(move || {
            first.look();
            schedule_tick(&first);
        });
        Supervisor { shared }
    }

    pub(crate) fn readers(&self) -> ReaderCount {
        if self.shared.present.load(Ordering::Acquire) {
            self.shared.signals.readers()
        } else {
            ReaderCount::Unknown
        }
    }
}

impl Drop for Supervisor {
    /// On `work`, so no look runs meanwhile: marks the watch closed (a
    /// look queued later does nothing, and none registers a listener
    /// again), removes the device-list listener and stops following.
    fn drop(&mut self) {
        let shared = &self.shared;
        shared.work.exec_sync(|| {
            shared.closed.store(true, Ordering::Release);
            drop(lock(&shared.devices).take());
            shared.lose(lock(&shared.current).take());
        });
    }
}

/// Looks again after [`BACKSTOP`], then schedules itself, until the watch
/// is closed or gone. It holds the watch weakly, so a dropped watch is
/// freed at once rather than when the tick fires.
fn schedule_tick(shared: &Arc<Shared>) {
    let Ok(when) = DispatchTime::try_from(BACKSTOP) else {
        return;
    };
    let weak: Weak<Shared> = Arc::downgrade(shared);
    let scheduled = shared.work.after(when, move || {
        let Some(shared) = weak.upgrade() else { return };
        if shared.closed.load(Ordering::Acquire) {
            return;
        }
        shared.look();
        schedule_tick(&shared);
    });
    if scheduled.is_err() {
        tracing::warn!("the reader watch's tick could not be scheduled");
    }
}

/// One block on the system object's device list, delivered on `notify`;
/// dropping it removes the registration.
pub(super) struct DeviceListListener {
    notify: DispatchRetained<DispatchQueue>,
    pub(super) block: ListenerBlock,
}

// SAFETY: as for `Following`: the block captures only an `Arc<Shared>`
// (`Send + Sync`), Rust never calls it outside tests, and block retain and
// release are atomic; the queue is `Send + Sync`. It is made, kept and
// dropped on `work`.
unsafe impl Send for DeviceListListener {}

impl DeviceListListener {
    fn add(shared: &Arc<Shared>) -> Result<DeviceListListener, i32> {
        let for_block = Arc::clone(shared);
        let block: ListenerBlock =
            RcBlock::new(move |_: u32, _: *mut CMIOObjectPropertyAddress| {
                let look = Arc::clone(&for_block);
                for_block.work.exec_async(move || look.look());
            });
        // SAFETY: the address is a live local; the block owns an
        // `Arc<Shared>` and a block still in flight on `notify` after the
        // watch's drop only enqueues a look that sees `closed`; Garim keeps
        // the block and the queue alive until the matching removal in
        // `Drop`.
        let status = unsafe {
            CMIOObjectAddPropertyListenerBlock(
                kCMIOObjectSystemObject,
                &device::address(kCMIOHardwarePropertyDevices),
                Some(&shared.notify),
                RcBlock::as_ptr(&block),
            )
        };
        if status != 0 {
            return Err(status);
        }
        Ok(DeviceListListener {
            notify: shared.notify.clone(),
            block,
        })
    }
}

impl Drop for DeviceListListener {
    fn drop(&mut self) {
        // SAFETY: removes exactly the registration `add` made, with the
        // same object, address, queue and block.
        let status = unsafe {
            CMIOObjectRemovePropertyListenerBlock(
                kCMIOObjectSystemObject,
                &device::address(kCMIOHardwarePropertyDevices),
                Some(&self.notify),
                RcBlock::as_ptr(&self.block),
            )
        };
        if status != 0 {
            tracing::warn!(
                status,
                "the reader watch's device-list listener could not be removed"
            );
        }
    }
}

/// The product's [`Follow`]: Garim Camera by its UID, its count and
/// liveness listened to as the feed's are. Liveness is checked by the
/// look, after the listeners are up, as `Feed::open` checks it.
pub(super) fn follow_garim_camera(signals: &Signals) -> Option<Following> {
    let device = device::find_device(GARIM_CAMERA_UID).ok()??;
    let watch = Arc::new(Watch::new(signals.clone(), Some(device)));
    let listening = match Listening::start(&watch, device) {
        Ok(listening) => listening,
        Err(failed) => {
            tracing::debug!(status = failed.status, "{}", failed.what);
            return None;
        }
    };
    let alive = move || device::is_listed(device) && device::is_alive(device);
    Some(Following::new(Box::new(alive), listening))
}
