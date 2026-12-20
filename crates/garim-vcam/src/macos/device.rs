// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim Camera through the Core Media I/O C API: property reads, the
//! lookup by UID, the sink by direction, the stream start and stop, and the
//! [`Watch`] that keeps the reader count and the device's presence current.
//!
//! Invariants: no device name, UID or object id is logged; every listener
//! callback and backstop tick runs on one private serial queue; a listening
//! made with [`Reads::On`] reads on the queue it was given; after
//! [`Listening`] drops no callback and no read touches Core Media I/O or the
//! signals.

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use garim_core::{Recovery, Stage, StageError};
use objc2_core_foundation::{
    CFIndex, CFRange, CFRetained, CFString, CFStringBuiltInEncodings, CFType,
};
use objc2_core_media::CMSimpleQueue;
use objc2_core_media_io::{
    CMIODeviceID, CMIODeviceStartStream, CMIODeviceStopStream, CMIOObjectAddPropertyListenerBlock,
    CMIOObjectGetPropertyData, CMIOObjectGetPropertyDataSize, CMIOObjectID,
    CMIOObjectPropertyAddress, CMIOObjectRemovePropertyListenerBlock, CMIOStreamCopyBufferQueue,
    CMIOStreamID, kCMIODevicePropertyDeviceIsAlive, kCMIODevicePropertyDeviceUID,
    kCMIODevicePropertyStreams, kCMIOHardwarePropertyDevices, kCMIOObjectPropertyElementMain,
    kCMIOObjectPropertyScopeGlobal, kCMIOObjectSystemObject, kCMIOStreamPropertyDirection,
};

use crate::camera::{ReaderCount, Signals};
use crate::reader_count::decode_reader_count;

/// `gclc`, the extension's custom device property holding the reader
/// count as decimal text (scope global, element 0).
const READER_COUNT: u32 = u32::from_be_bytes(*b"gclc");

/// How often the reader count and presence are read even without a
/// notification, in case one is lost (ADR-0011).
pub(super) const BACKSTOP: Duration = Duration::from_secs(5);

/// The most UTF-16 units a UID may have to be compared; Garim Camera's has
/// 36.
const UID_CAPACITY: usize = 64;

/// The most characters of a reader count: a `u32` in decimal.
const COUNT_CAPACITY: usize = 10;

pub(super) const WAIT_FOR_DEVICE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

/// A system call of a start that failed: what failed and its status. Not
/// logged here: `SinkCamera::start` logs once per change of what failed,
/// since the loop tries on every pass while not feeding (ADR-0023).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Failed {
    pub(super) what: &'static str,
    pub(super) status: i32,
}

pub(super) fn address(selector: u32) -> CMIOObjectPropertyAddress {
    CMIOObjectPropertyAddress {
        mSelector: selector,
        mScope: kCMIOObjectPropertyScopeGlobal,
        mElement: kCMIOObjectPropertyElementMain,
    }
}

/// The object ids a list property holds, or its status on failure.
pub(super) fn read_ids(object: CMIOObjectID, selector: u32) -> Result<Vec<CMIOObjectID>, i32> {
    let address = address(selector);
    let mut size = 0_u32;
    // SAFETY: `address` is a live local, no qualifier is passed (size 0,
    // null), and `size` is a writable local.
    let status =
        unsafe { CMIOObjectGetPropertyDataSize(object, &address, 0, ptr::null(), &mut size) };
    if status != 0 {
        return Err(status);
    }
    let unit = size_of::<CMIOObjectID>();
    let mut ids = vec![0; usize::try_from(size).unwrap_or(0) / unit];
    let capacity = u32::try_from(ids.len() * unit).unwrap_or(0);
    let mut used = 0_u32;
    // SAFETY: `ids` owns `capacity` writable bytes, the size passed; the
    // address and `used` are live locals.
    let status = unsafe {
        CMIOObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            capacity,
            &mut used,
            ids.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return Err(status);
    }
    ids.truncate(usize::try_from(used).unwrap_or(0) / unit);
    Ok(ids)
}

/// A 4-byte property, only when exactly 4 bytes were read.
pub(super) fn read_u32(object: CMIOObjectID, selector: u32) -> Option<u32> {
    let address = address(selector);
    let (mut value, mut used) = (0_u32, 0_u32);
    let size = size_of::<u32>() as u32;
    // SAFETY: `value` is a writable local of the 4 bytes passed; the
    // address and `used` are live locals.
    let status = unsafe {
        CMIOObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            size,
            &mut used,
            (&raw mut value).cast(),
        )
    };
    (status == 0 && used == size).then_some(value)
}

/// A property whose value is a Core Foundation object the caller owns
/// (+1), such as a UID or the reader count.
fn read_object(object: CMIOObjectID, selector: u32) -> Option<CFRetained<CFType>> {
    let address = address(selector);
    let mut value: *mut c_void = ptr::null_mut();
    let mut used = 0_u32;
    let size = size_of::<*mut c_void>() as u32;
    // SAFETY: `value` is a writable local of the pointer size passed; the
    // address and `used` are live locals.
    let status = unsafe {
        CMIOObjectGetPropertyData(
            object,
            &address,
            0,
            ptr::null(),
            size,
            &mut used,
            (&raw mut value).cast(),
        )
    };
    // SAFETY: `value` is what the read just wrote, with its status and
    // the byte count it used.
    unsafe { take_object(status, used, size, value) }
}

/// The object a property read returned, owned, only when the read
/// succeeded, filled exactly `size` bytes and gave a non-null pointer.
/// Otherwise nothing is released: a pointer from a partial or failed read
/// may be garbage, so it is never handed to Core Foundation.
///
/// # Safety
///
/// When `status` is 0 and `used` equals `size`, `value` is null or an
/// object retained for the caller (`CMIOHardwareDevice.h`,
/// kCMIODevicePropertyDeviceUID) that nothing else owns.
pub(super) unsafe fn take_object(
    status: i32,
    used: u32,
    size: u32,
    value: *mut c_void,
) -> Option<CFRetained<CFType>> {
    if status != 0 || used != size {
        return None;
    }
    let value = NonNull::new(value.cast::<CFType>())?;
    // SAFETY: the caller's contract: a +1 object, owned here once.
    Some(unsafe { CFRetained::from_raw(value) })
}

/// The string's UTF-8 bytes in `buffer`, only when every character fits.
fn utf8_into<'b>(string: &CFString, buffer: &'b mut [u8]) -> Option<&'b [u8]> {
    let length = string.length();
    let capacity = CFIndex::try_from(buffer.len()).ok()?;
    if !(0..=capacity).contains(&length) {
        return None;
    }
    let mut used: CFIndex = 0;
    // SAFETY: the range lies within the string's length; `buffer` is
    // writable for the `capacity` bytes passed and `used` is a live local.
    let converted = unsafe {
        string.bytes(
            CFRange {
                location: 0,
                length,
            },
            CFStringBuiltInEncodings::EncodingUTF8.0,
            0,
            false,
            buffer.as_mut_ptr(),
            capacity,
            &mut used,
        )
    };
    let used = usize::try_from(used).ok()?;
    (converted == length && used <= buffer.len()).then(|| &buffer[..used])
}

/// The reader count a `gclc` value gives: `Unknown` unless it is a string
/// of at most 10 characters that [`decode_reader_count`] accepts.
pub(super) fn readers_from(value: Option<CFRetained<CFType>>) -> ReaderCount {
    let Some(Ok(string)) = value.map(CFRetained::downcast::<CFString>) else {
        return ReaderCount::Unknown;
    };
    let mut buffer = [0_u8; COUNT_CAPACITY];
    utf8_into(&string, &mut buffer).map_or(ReaderCount::Unknown, decode_reader_count)
}

/// `Unknown` for a device that is not listed or not alive, without
/// reading it: a gone device's last count must not keep a camera open.
pub(super) fn readers_for(present: bool, read: impl FnOnce() -> ReaderCount) -> ReaderCount {
    if present {
        read()
    } else {
        ReaderCount::Unknown
    }
}

fn read_readers(device: CMIODeviceID) -> ReaderCount {
    readers_from(read_object(device, READER_COUNT))
}

fn has_uid(device: CMIODeviceID, uid: &str) -> bool {
    let Some(Ok(string)) =
        read_object(device, kCMIODevicePropertyDeviceUID).map(CFRetained::downcast::<CFString>)
    else {
        return false;
    };
    let mut buffer = [0_u8; UID_CAPACITY];
    utf8_into(&string, &mut buffer).is_some_and(|bytes| bytes.eq_ignore_ascii_case(uid.as_bytes()))
}

/// The device's UID, as [`uid_from`] gives it.
pub(super) fn read_uid(device: CMIODeviceID) -> Option<String> {
    uid_from(read_object(device, kCMIODevicePropertyDeviceUID))
}

/// The most UTF-16 units a UID of another device may have. Any camera
/// extension sets its own UID, so its length sizes an allocation only up to
/// this bound; real UIDs are far shorter (Garim Camera's has 36).
const MAX_UID_UNITS: usize = 1024;

/// The UID a `kCMIODevicePropertyDeviceUID` value gives, whole: `None`
/// unless it is a string of at most [`MAX_UID_UNITS`] UTF-16 units that is
/// valid Unicode (a lone surrogate gives `None`).
pub(super) fn uid_from(value: Option<CFRetained<CFType>>) -> Option<String> {
    let Some(Ok(string)) = value.map(CFRetained::downcast::<CFString>) else {
        return None;
    };
    let units = usize::try_from(string.length()).ok()?;
    if units > MAX_UID_UNITS {
        return None;
    }
    // At most 3 UTF-8 bytes per UTF-16 unit.
    let mut buffer = vec![0_u8; units * 3];
    let used = utf8_into(&string, &mut buffer)?.len();
    buffer.truncate(used);
    String::from_utf8(buffer).ok()
}

/// The listed device whose UID is `uid`, ignoring ASCII case. Fails when
/// the device list cannot be read.
pub(super) fn find_device(uid: &str) -> Result<Option<CMIODeviceID>, Failed> {
    let devices =
        read_ids(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices).map_err(|status| {
            Failed {
                what: "the Core Media I/O device list could not be read",
                status,
            }
        })?;
    Ok(devices.into_iter().find(|&device| has_uid(device, uid)))
}

pub(super) fn is_alive(device: CMIODeviceID) -> bool {
    read_u32(device, kCMIODevicePropertyDeviceIsAlive) == Some(1)
}

pub(super) fn is_listed(device: CMIODeviceID) -> bool {
    read_ids(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices)
        .is_ok_and(|devices| devices.contains(&device))
}

/// The device's first stream whose direction is 0, output: the sink the
/// host feeds. Chosen by direction, not by place in the list.
pub(super) fn find_sink(device: CMIODeviceID) -> Option<CMIOStreamID> {
    let streams = read_ids(device, kCMIODevicePropertyStreams).ok()?;
    streams
        .into_iter()
        .find(|&stream| read_u32(stream, kCMIOStreamPropertyDirection) == Some(0))
}

/// Registered with the queue so the call matches every known feeder's;
/// removals are seen as a falling queue count instead.
extern "C-unwind" fn queue_altered(_: CMIOStreamID, _: *mut c_void, _: *mut c_void) {}

/// The sink's buffer queue, owned by the caller.
pub(super) fn copy_buffer_queue(sink: CMIOStreamID) -> Result<CFRetained<CMSimpleQueue>, Failed> {
    let mut queue: *mut CMSimpleQueue = ptr::null_mut();
    // SAFETY: the proc touches nothing and gets a null refCon; `queue` is
    // a writable local.
    let status = unsafe {
        CMIOStreamCopyBufferQueue(sink, Some(queue_altered), ptr::null_mut(), &mut queue)
    };
    // SAFETY: a non-null queue is returned retained for the caller
    // (`CMIOHardwareStream.h`), and this is its only owner.
    let owned = NonNull::new(queue).map(|p| unsafe { CFRetained::from_raw(p) });
    match owned {
        Some(queue) if status == 0 => Ok(queue),
        _ => Err(Failed {
            what: "the sink's buffer queue could not be copied",
            status,
        }),
    }
}

/// Starts the sink stream.
pub(super) fn start_stream(device: CMIODeviceID, sink: CMIOStreamID) -> Result<(), Failed> {
    // SAFETY: both ids come from this lookup; the call takes no pointer.
    let status = unsafe { CMIODeviceStartStream(device, sink) };
    if status != 0 {
        return Err(Failed {
            what: "the sink stream could not be started",
            status,
        });
    }
    Ok(())
}

/// Stops a stream [`start_stream`] started; whether it stopped.
pub(super) fn stop_stream(device: CMIODeviceID, sink: CMIOStreamID) -> bool {
    // SAFETY: both ids come from this lookup and the stream was started
    // with them; the call takes no pointer.
    let status = unsafe { CMIODeviceStopStream(device, sink) };
    if status != 0 {
        tracing::warn!(status, "the sink stream could not be stopped");
    }
    status == 0
}

/// What a [`Listening`]'s reads keep current, shared with the output
/// thread.
pub(super) struct Watch {
    signals: Signals,
    /// Listed and alive. Starts `true`: the lookup just found it alive.
    present: AtomicBool,
    closed: AtomicBool,
    /// `None` for a feed with no device, in tests: nothing is read.
    device: Option<CMIODeviceID>,
    /// Told of each read that passes the `closed` check, so a test sees
    /// where and whether a read ran on a watch with no device.
    #[cfg(test)]
    read_hook: std::sync::Mutex<Option<ReadHook>>,
}

#[cfg(test)]
type ReadHook = Box<dyn Fn() + Send + Sync>;

impl Watch {
    pub(super) fn new(signals: Signals, device: Option<CMIODeviceID>) -> Watch {
        Watch {
            signals,
            present: AtomicBool::new(true),
            closed: AtomicBool::new(false),
            device,
            #[cfg(test)]
            read_hook: std::sync::Mutex::new(None),
        }
    }

    /// Sets the hook `refresh` calls on each read that is not refused. The
    /// hook must not capture this `Watch`, or the two keep each other alive.
    #[cfg(test)]
    pub(super) fn on_read(&self, hook: ReadHook) {
        *self
            .read_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(hook);
    }

    #[cfg(test)]
    fn tell_read_hook(&self) {
        let hook = self
            .read_hook
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(hook) = hook.as_ref() {
            hook();
        }
    }

    pub(super) fn present(&self) -> bool {
        self.present.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn set_present(&self, present: bool) {
        self.present.store(present, Ordering::Release);
    }

    pub(super) fn close(&self) {
        self.closed.store(true, Ordering::Release);
    }

    /// Reads everything again, never trusting which property fired. Called
    /// from system frames, which an unwind must not cross: a panic stores
    /// `Unknown` readers. It runs on one queue per device (the feed's
    /// listening queue, or the reader watch's `work`), so reads do not
    /// overlap and each store is of the value read last.
    pub(super) fn refresh(&self) {
        let read = catch_unwind(AssertUnwindSafe(|| {
            if self.closed.load(Ordering::Acquire) {
                return;
            }
            #[cfg(test)]
            self.tell_read_hook();
            let Some(device) = self.device else { return };
            let present = is_listed(device) && is_alive(device);
            self.present.store(present, Ordering::Release);
            self.signals
                .set_readers(readers_for(present, || read_readers(device)));
        }));
        if read.is_err() {
            self.signals.set_readers(ReaderCount::Unknown);
        }
    }
}

/// `'!obj'`, `kCMIOHardwareBadObjectError` (`CMIOHardware.h`): the object
/// id does not map to an object. 560947818.
pub(super) const BAD_OBJECT: i32 = i32::from_be_bytes(*b"!obj");

/// What the device list says of a device after a listener on it could not
/// be removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeviceAfterRemoval {
    /// The device list could not be read.
    Unreadable,
    /// The list was read and does not hold the id.
    Absent,
    /// The id is listed and still answers with Garim Camera's identifier.
    ListedAnswering,
    /// The id is listed and does not answer with Garim Camera's identifier.
    ListedSilent,
}

/// Where `device` stands, from `list` (`None` when the device list could
/// not be read). `answers` is asked only when the list was read and holds
/// `device`: another Garim Camera under a new id does not matter here.
pub(super) fn device_after_removal(
    list: Option<&[CMIOObjectID]>,
    device: CMIOObjectID,
    answers: impl FnOnce() -> bool,
) -> DeviceAfterRemoval {
    match list {
        None => DeviceAfterRemoval::Unreadable,
        Some(list) if !list.contains(&device) => DeviceAfterRemoval::Absent,
        Some(_) if answers() => DeviceAfterRemoval::ListedAnswering,
        Some(_) => DeviceAfterRemoval::ListedSilent,
    }
}

/// Reads the device list once and `device`'s identifier at most once.
/// Assumes `device` was Garim Camera, as every caller of
/// [`Listening::start`] guarantees (the reader watch follows the device by
/// that identifier and the feed opens it by it): a device of another
/// identifier would read as `ListedSilent` while it still lives.
pub(super) fn read_device_after_removal(device: CMIOObjectID) -> DeviceAfterRemoval {
    let list = read_ids(kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices);
    device_after_removal(list.as_deref().ok(), device, || {
        has_uid(device, super::GARIM_CAMERA_UID)
    })
}

/// Whether a removal that answered `status` on `object` failed only because
/// its device went away. A device that goes away (its extension replaced or
/// stopped) takes its listeners with it, and Core Media I/O then answers
/// `BAD_OBJECT` for the removal: that is the expected end, not a fault. It
/// counts only when the device list was read and no longer shows the device
/// as Garim Camera; an unreadable list, a device still answering, the system
/// object or any other status stays a fault. `after` is asked only for
/// `BAD_OBJECT` on an object other than the system object.
pub(super) fn removal_went_with_the_device(
    object: CMIOObjectID,
    status: i32,
    after: impl FnOnce() -> DeviceAfterRemoval,
) -> bool {
    status == BAD_OBJECT
        && object != kCMIOObjectSystemObject
        && matches!(
            after(),
            DeviceAfterRemoval::Absent | DeviceAfterRemoval::ListedSilent
        )
}

pub(super) type ListenerBlock = RcBlock<dyn Fn(u32, *mut CMIOObjectPropertyAddress)>;

/// Where a [`Listening`]'s reads of the device run.
pub(super) enum Reads {
    /// On the listening's own queue, read once when it is made, with its
    /// own 5 s backstop: the feed, which has no other queue.
    OnItsQueue,
    /// On the queue given: the block only enqueues the read there. The
    /// listening itself reads nothing and has no backstop; its owner reads
    /// on that queue (so no two reads of the device overlap) and drops the
    /// listening on that queue (so a read already handed over runs after
    /// the drop and sees the watch closed). The reader watch.
    On(DispatchRetained<DispatchQueue>),
}

/// One listener block on the reader count, the device's liveness and the
/// device list, delivered to a private serial queue; with
/// [`Reads::OnItsQueue`] also the 5 s backstop on the same queue. Dropping
/// it removes the listeners and waits until no callback can still run; with
/// [`Reads::On`] a read a callback already handed over may still run
/// afterwards, and is refused.
pub(super) struct Listening {
    queue: DispatchRetained<DispatchQueue>,
    block: ListenerBlock,
    registered: Vec<(CMIOObjectID, CMIOObjectPropertyAddress)>,
    watch: Arc<Watch>,
}

impl Listening {
    /// Listens to `device`'s reader count and liveness and to the device
    /// list, as [`Listening::over`] does.
    pub(super) fn start(
        watch: &Arc<Watch>,
        device: CMIODeviceID,
        reads: Reads,
    ) -> Result<Listening, Failed> {
        let properties = [
            (device, READER_COUNT),
            (device, kCMIODevicePropertyDeviceIsAlive),
            (kCMIOObjectSystemObject, kCMIOHardwarePropertyDevices),
        ];
        Listening::over(watch, &properties, reads)
    }

    /// Registers the one block on each `(object, selector)`. With
    /// [`Reads::OnItsQueue`] it also reads once on the queue, so the signals
    /// hold values before the first frame, and starts the backstop; with
    /// [`Reads::On`] it reads nothing. Fails when a registration fails; what
    /// was registered is removed.
    pub(super) fn over(
        watch: &Arc<Watch>,
        properties: &[(CMIOObjectID, u32)],
        reads: Reads,
    ) -> Result<Listening, Failed> {
        let for_block = Arc::clone(watch);
        let block: ListenerBlock = match &reads {
            Reads::OnItsQueue => RcBlock::new(move |_: u32, _: *mut CMIOObjectPropertyAddress| {
                for_block.refresh();
            }),
            Reads::On(queue) => {
                let queue = queue.clone();
                RcBlock::new(move |_: u32, _: *mut CMIOObjectPropertyAddress| {
                    let watch = Arc::clone(&for_block);
                    queue.exec_async(move || watch.refresh());
                })
            }
        };
        let mut listening = Listening {
            queue: DispatchQueue::new("me.netwalk.garim.vcam", None),
            block,
            registered: Vec::with_capacity(properties.len()),
            watch: Arc::clone(watch),
        };
        for &(object, selector) in properties {
            listening.add(object, selector)?;
        }
        if let Reads::OnItsQueue = reads {
            listening.queue.exec_sync(|| watch.refresh());
            schedule_backstop(listening.queue.clone(), Arc::clone(watch));
        }
        Ok(listening)
    }

    /// The listener block, so a test can call it as Core Media I/O would.
    #[cfg(test)]
    pub(super) fn block(&self) -> &ListenerBlock {
        &self.block
    }

    fn add(&mut self, object: CMIOObjectID, selector: u32) -> Result<(), Failed> {
        let address = address(selector);
        // SAFETY: the block captures an `Arc<Watch>` and, for `Reads::On`, a
        // dispatch queue handle, both `Send + Sync`; the `OnItsQueue` block's
        // `refresh` catches its own panics, and the `On` block cannot panic
        // (an `Arc` clone and one `exec_async`); Garim keeps the block and
        // the queue alive until the matching removal in `Drop`.
        let status = unsafe {
            CMIOObjectAddPropertyListenerBlock(
                object,
                &address,
                Some(&self.queue),
                RcBlock::as_ptr(&self.block),
            )
        };
        if status != 0 {
            return Err(Failed {
                what: "a Core Media I/O listener could not be added",
                status,
            });
        }
        self.registered.push((object, address));
        Ok(())
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        for (object, address) in &self.registered {
            // SAFETY: removes exactly a registration `add` made, with the
            // same object, address, queue and block.
            let status = unsafe {
                CMIOObjectRemovePropertyListenerBlock(
                    *object,
                    address,
                    Some(&self.queue),
                    RcBlock::as_ptr(&self.block),
                )
            };
            if status == 0 {
                continue;
            }
            if removal_went_with_the_device(*object, status, || read_device_after_removal(*object))
            {
                tracing::debug!(status, "a Core Media I/O listener went with its device");
            } else {
                tracing::warn!(status, "a Core Media I/O listener could not be removed");
            }
        }
        // Every callback runs on this serial queue, so once this returns
        // none is in flight. For `Reads::On` the owner drops this on that
        // queue, so a read a callback already handed over runs after this,
        // sees `closed`, and does nothing.
        let watch = &self.watch;
        self.queue.exec_sync(|| watch.close());
    }
}

/// Reads again after [`BACKSTOP`], then schedules itself, until closed.
fn schedule_backstop(queue: DispatchRetained<DispatchQueue>, watch: Arc<Watch>) {
    let Ok(when) = DispatchTime::try_from(BACKSTOP) else {
        return;
    };
    let again = queue.clone();
    let scheduled = queue.after(when, move || {
        if watch.closed.load(Ordering::Acquire) {
            return;
        }
        watch.refresh();
        schedule_backstop(again, watch);
    });
    if scheduled.is_err() {
        tracing::warn!("the reader-count backstop could not be scheduled");
    }
}

/// Contract item 2 with the camera extension (the value's form is pinned in
/// `tests.rs`): the reader count's selector, scope and element are those
/// `DeviceSource.swift` names its property by, `4cc_<selector>_<scope>_
/// <element>` (Apple's WWDC22 session 10022); the element is read as the
/// decimal number in the name, as Apple's sample names it (`0000`). The
/// read itself (`read_readers`) needs the installed extension's device and
/// is not pinned here.
#[cfg(test)]
mod contract_tests {
    use super::super::tests::{DEVICE_SOURCE, contract_line};
    use super::{READER_COUNT, address};

    #[test]
    fn contract_the_reader_count_address_is_the_extensions() {
        let line = contract_line(DEVICE_SOURCE, "CMIOExtensionProperty(rawValue: \"4cc_");
        let (_, name) = line.split_once('"').unwrap();
        let (name, _) = name.split_once('"').unwrap();
        let parts: Vec<&str> = name.split('_').collect();
        let [prefix, selector, scope, element] = parts[..] else {
            panic!("not 4cc_<selector>_<scope>_<element>: {name:?}");
        };
        assert_eq!(prefix, "4cc");
        let code = |text: &str| u32::from_be_bytes(text.as_bytes().try_into().unwrap());
        assert_eq!(READER_COUNT, code(selector));
        let address = address(READER_COUNT);
        assert_eq!(address.mSelector, code(selector));
        assert_eq!(address.mScope, code(scope));
        assert_eq!(address.mElement, element.parse::<u32>().unwrap());
    }
}
