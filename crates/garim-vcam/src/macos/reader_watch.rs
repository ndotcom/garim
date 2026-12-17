// SPDX-License-Identifier: GPL-3.0-or-later
//! The reader watch of macOS (ADR-0012, amendment of 2026-12-02): Garim
//! Camera's reader count kept current with no feed and no stream.
//!
//! Two private serial queues of the watch's own, and one per device
//! followed. Core Media I/O delivers the device-list notification on
//! `notify`, whose block only enqueues a look on `work`; it delivers the
//! device's notifications on its listening's own queue, whose block only
//! enqueues a read on `work`; every look, the 5 s tick and the drop's
//! clean-up run on `work`. So no Core Media I/O call is ever made from
//! inside a block Core Media I/O delivered: whether a listener's removal
//! waits for a block in flight is not documented (`tests.rs`, header).
//! `notify` and `work` never wait on each other; `work` waits on a
//! listening's queue only when that listening is dropped, and that queue
//! never waits on `work`.
//! The set-up driver relies on looks running one at a time on `work` and
//! each being reported at its end: it counts two listed looks taken in
//! after a read as proof that the second began after that read answered.
//!
//! Invariants: the count reads `Unknown` while Garim Camera is not
//! followed (absent, not alive, before the first look, after a panic), so
//! a count that cannot be read never opens the camera; a known count was
//! read at most 10 s ago: looks begin about 5 s apart, each reads the
//! count itself on `work`, where every other read of it also runs, a look
//! is dated by its beginning, and the count is unknown once two looks were
//! missed, even if `work` stalls in a system call or no tick can be
//! scheduled. A late tick only makes the count `Unknown` sooner. The cost:
//! a notice's read waits behind a look in progress, so while a look is
//! stalled in a system call the count stays as last read, a reader that
//! joined or left meanwhile unseen, until it reads `Unknown` 10 s after
//! that look began. The 10 s count the time the Mac is awake: `Instant`
//! and dispatch timers both stop during sleep, so the count from before a
//! sleep stands until the first look after wake. A look that itself takes
//! longer than 5 s makes the count read `Unknown` for that gap, the safe
//! direction: the camera is not opened. After the watch is dropped no look
//! touches Core Media I/O or the count; no device name, UID or id is
//! logged.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2_core_media_io::{
    CMIOObjectAddPropertyListenerBlock, CMIOObjectPropertyAddress,
    CMIOObjectRemovePropertyListenerBlock, kCMIOHardwarePropertyDevices, kCMIOObjectSystemObject,
};

use super::GARIM_CAMERA_UID;
use super::device::{self, BACKSTOP, Failed, ListenerBlock, Listening, Reads, Watch};
use crate::camera::{ReaderCount, Signals};
use crate::reader_watch::ReaderWatch;

/// How long ago the last completed look may have begun before the count is
/// `Unknown`: two missed looks. Published as
/// [`reader_count_stale_after`](crate::reader_count_stale_after).
pub(crate) const STALE_AFTER: Duration = BACKSTOP.saturating_mul(2);

/// `Shared::looked` before any look has completed.
const NEVER: u64 = u64::MAX;

/// Told after each look whether a device is followed and alive.
pub(super) type OnLook = Box<dyn Fn(bool) + Send + Sync>;

/// Looks Garim Camera up and starts following it, writing its count into
/// the signals given; `Ok(None)` when there is nothing to follow, `Err`
/// when a system call failed. A seam: the tests give their own.
pub(super) type Follow = Arc<
    dyn Fn(&Signals, &DispatchRetained<DispatchQueue>) -> Result<Option<Following>, Failed>
        + Send
        + Sync,
>;

/// This system's reader watch, always `Some` on macOS: it returns at once,
/// having made two queues and enqueued the first look; the lookup and the
/// listener registrations (the process's first Core Media I/O call, about
/// 57-174 ms, ADR-0023) run on the watch's own queue, never on the
/// caller's thread. Until that look has run, and whenever Garim Camera is
/// absent or not alive, or the last completed look began more than 10 s
/// ago, [`ReaderWatch::readers`] is `Unknown`. A device-list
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
    pub(super) signals: Signals,
    /// A device is followed and was alive at the last look.
    pub(super) present: AtomicBool,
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
    /// A failed follow was logged since the last one that succeeded.
    follow_logged: AtomicBool,
    /// What `looked` counts from.
    born: Instant,
    /// Nanoseconds from `born` to the beginning of the last completed look,
    /// or [`NEVER`].
    looked: AtomicU64,
    /// The driver setup's "camera listed" (`Supervisor::on_look`); set once.
    on_look: OnceLock<OnLook>,
}

/// A device being followed: its `Listening` keeps the count current, and
/// `alive` says whether the device is still listed and alive.
pub(super) struct Following {
    alive: Box<dyn Fn() -> bool + Send>,
    _listening: Listening,
}

// SAFETY: `Listening` is not `Send` only because `block2` cannot express
// a thread-safe block. Its block captures an `Arc<Watch>` and the `work`
// queue handle (both `Send + Sync`); Rust does not call it outside tests
// (Core Media I/O does, on the listening's own queue, and the block only
// enqueues a read on `work`); the block runtime's retain and release are
// atomic, so the block may be released on any thread. Its queue is `Send +
// Sync`, the rest plain data, and `alive` is `Send`. Every access to a
// `Following` goes through `Shared::current`'s mutex, so none is
// concurrent.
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
            follow_logged: AtomicBool::new(false),
            born: Instant::now(),
            looked: AtomicU64::new(NEVER),
            on_look: OnceLock::new(),
        }
    }

    /// Runs on `work` only (tests aside). Called from dispatch blocks, which
    /// an unwind must not cross: a panic leaves nothing followed and the
    /// count `Unknown`, and the next look starts clean. Every look, a
    /// panicking one too, records when it began, once it has completed: a
    /// count it leaves known was read after that instant.
    pub(super) fn look(self: &Arc<Shared>) {
        let began = Instant::now();
        if catch_unwind(AssertUnwindSafe(|| self.look_once())).is_err() {
            self.lose(lock(&self.current).take());
        }
        let since = began.saturating_duration_since(self.born);
        let nanos = u64::try_from(since.as_nanos()).unwrap_or(NEVER - 1);
        self.looked.store(nanos, Ordering::Release);
        // No lock of the watch is held here: `look_once` has released
        // `current` and `devices`.
        self.tell_hook();
    }

    /// Tells the look hook, if one is set, whether a device is followed and
    /// alive. Called from dispatch blocks, which an unwind must not cross: a
    /// panicking hook is logged with fixed text and the look stands.
    fn tell_hook(&self) {
        if let Some(hook) = self.on_look.get() {
            let present = self.present.load(Ordering::Acquire);
            if catch_unwind(AssertUnwindSafe(|| hook(present))).is_err() {
                tracing::error!("the reader watch's look hook panicked");
            }
        }
    }

    /// When the last completed look began; `None` before the first.
    pub(super) fn last_look(&self) -> Option<Instant> {
        match self.looked.load(Ordering::Acquire) {
            NEVER => None,
            nanos => Some(self.born + Duration::from_nanos(nanos)),
        }
    }

    /// The device `follow` gave, or `None`; a failure is logged once until
    /// a follow succeeds again, with its status and fixed text only.
    fn follow_now(&self) -> Option<Following> {
        match (self.follow)(&self.signals, &self.work) {
            Ok(following) => {
                if following.is_some() {
                    self.follow_logged.store(false, Ordering::Release);
                }
                following
            }
            Err(failed) => {
                if !self.follow_logged.swap(true, Ordering::AcqRel) {
                    tracing::warn!(status = failed.status, "{}", failed.what);
                }
                None
            }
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
        *current = self.follow_now().filter(|following| (following.alive)());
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
        shared
            .work
            .exec_async(move || tick_once(&first, schedule_tick));
        Supervisor { shared }
    }

    /// Calls `hook` after each later look, and once at once if a look has
    /// already completed, so a hook set after the first look does not wait
    /// for the next. Runs on `work`, so it races no look. Only the first
    /// hook is kept.
    pub(super) fn on_look(&self, hook: OnLook) {
        let shared = Arc::clone(&self.shared);
        self.shared.work.exec_async(move || {
            if shared.on_look.set(hook).is_err() {
                return;
            }
            if shared.last_look().is_some() {
                shared.tell_hook();
            }
        });
    }

    pub(crate) fn readers(&self) -> ReaderCount {
        self.readers_at(Instant::now())
    }

    /// [`Supervisor::readers`] as at `now`: `Unknown` when nothing is
    /// followed or the last completed look began more than [`STALE_AFTER`]
    /// before `now`, so the bound holds even when `work` has stalled.
    pub(super) fn readers_at(&self, now: Instant) -> ReaderCount {
        let shared = &self.shared;
        let fresh = shared
            .last_look()
            .is_some_and(|looked| now.saturating_duration_since(looked) <= STALE_AFTER);
        if fresh && shared.present.load(Ordering::Acquire) {
            shared.signals.readers()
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

/// One turn of the tick: arms the next, then looks, so looks begin about
/// [`BACKSTOP`] apart (dispatch timers have leeway; a late tick only makes
/// the count `Unknown` sooner).
pub(super) fn tick_once(shared: &Arc<Shared>, arm: impl FnOnce(&Arc<Shared>)) {
    arm(shared);
    shared.look();
}

/// After [`BACKSTOP`], schedules itself again and then looks
/// ([`tick_once`]), until the watch is closed or gone, so a slow look does
/// not push the next one later. It holds the watch weakly, so a dropped
/// watch is freed at once rather than when the tick fires.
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
        tick_once(&shared, schedule_tick);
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

// SAFETY: as for `Following`. The block captures only an `Arc<Shared>`
// (`Send + Sync`); Rust does not call it outside tests (Core Media I/O
// does, on `notify`); the block runtime's retain and release are atomic,
// so it may be retained or released on any thread; the queue is `Send +
// Sync`. Every access to a listener goes through `Shared::devices`'
// mutex, so none is concurrent.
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
/// look, after the listeners are up, as `Feed::open` checks it, and that
/// check reads the count again. Every read of the device runs on `work`:
/// the look's own through `alive`, which runs right after the follow, and
/// the listener's, which only enqueues; so a look that leaves a known count
/// read it after it began.
pub(super) fn follow_garim_camera(
    signals: &Signals,
    work: &DispatchRetained<DispatchQueue>,
) -> Result<Option<Following>, Failed> {
    let Some(device) = device::find_device(GARIM_CAMERA_UID)? else {
        return Ok(None);
    };
    let watch = Arc::new(Watch::new(signals.clone(), Some(device)));
    let listening = Listening::start(&watch, device, Reads::On(work.clone()))?;
    let for_look = Arc::clone(&watch);
    let alive = move || {
        for_look.refresh();
        for_look.present()
    };
    Ok(Some(Following::new(Box::new(alive), listening)))
}
