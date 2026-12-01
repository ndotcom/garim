// SPDX-License-Identifier: GPL-3.0-or-later
//! The threads that call Media Foundation: one owner thread per open
//! camera, and a short-lived thread per listing.
//!
//! Each runs in the multithreaded apartment with Media Foundation started
//! on it, and stops both itself, so the caller's thread
//! and its apartment are never touched. The owner thread opens the camera,
//! answers `open`, serves the timeout hook's "still listed?" requests, and
//! closes in this order: the publisher first
//! (receivers wake at once), then the reader taken out of its slot, its
//! flush and the wait for `OnFlush`, then release and shut-down; if the
//! flush never comes, everything is leaked instead (never a use after
//! shut-down). The process's one-camera guard is held until that sequence
//! ends, and is leaked with the rest.
//!
//! Every function that calls Media Foundation takes the gate's [`Ready`].
//! Logs carry status codes only: never a symbolic link or a name.

use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::{Acquire, Release};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
#[cfg(test)]
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ::windows::Win32::Foundation::E_ACCESSDENIED;
use ::windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaSource, IMFMediaType, IMFSourceReader,
    IMFSourceReaderCallback, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_MEDIATYPE_EQUAL_FORMAT_DATA,
    MF_MEDIATYPE_EQUAL_FORMAT_TYPES, MF_MEDIATYPE_EQUAL_MAJOR_TYPES, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_SUBTYPE, MF_SOURCE_READER_ASYNC_CALLBACK,
    MF_SOURCE_READER_CURRENT_TYPE_INDEX, MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_VERSION,
    MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
    MFEnumDeviceSources, MFSTARTUP_LITE, MFShutdown, MFStartup, MFVideoFormat_MJPG,
    MFVideoFormat_NV12, MFVideoFormat_YUY2,
};
use ::windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use ::windows::core::{GUID, PWSTR};
use garim_core::{CaptureErrorKind, FrameSize, Recovery, Stage, StageError};

use super::available::Ready;
use super::callback::{Callback, Reader, Requester, Shared};
use super::types::{SampleLayout, sample_layout};
use crate::capture::{ActiveFormat, CaptureRequest, Device, DeviceFormat, DeviceId, RateRange};
use crate::choose::media_foundation::{NativeType, Subtype, fps_of, pick};
use crate::open_guard::OpenGuard;

/// How long `open` waits for the owner thread's answer. Only OpenCV's MSMF
/// backend (10 000 ms per grab, the first included) and Chromium (200 x
/// 50 ms retries) bound anything around opening, both at 10 s; Qt, SDL3,
/// GStreamer and OBS wait without limit.
pub(crate) const OPEN_BOUND: Duration = Duration::from_secs(10);

/// How long close waits for `OnFlush` before leaking instead: the open
/// bound again, as no project read waits for a flush at all. To be
/// measured on real cameras.
pub(crate) const FLUSH_BOUND: Duration = Duration::from_secs(10);

/// How long dropping a camera waits for its owner thread to close:
/// ADR-0016's "release within a second" (ADR-0008).
pub(crate) const DROP_BOUND: Duration = Duration::from_secs(1);

pub(crate) fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

fn capture(kind: CaptureErrorKind) -> StageError {
    StageError::capture(kind)
}

/// What every call returns when the gate says no: nothing but installing
/// Media Foundation mends it.
pub(crate) const NO_MEDIA_FOUNDATION: StageError = StageError {
    stage: Stage::Capture(CaptureErrorKind::Other),
    recovery: Recovery::Fatal,
};

/// What the owner thread does, in order; noted by the tests' trace.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Step {
    EnterApartment,
    StartMediaFoundation,
    TakePublisher,
    TakeReader,
    Flush,
    ReleaseReader,
    ShutDownSource,
    ShutDownActivation,
    StopMediaFoundation,
    LeaveApartment,
    Leak,
    ReleaseGuard,
    CheckListed,
}

/// Where the threads note their steps: nowhere outside tests.
#[derive(Clone, Default)]
pub(crate) struct Trace {
    #[cfg(test)]
    pub(crate) seen: Option<Arc<Seen>>,
}

/// The steps noted, and a hook run at each (it may block, to stall a
/// thread at a step).
#[cfg(test)]
pub(crate) struct Seen {
    pub(crate) steps: Mutex<Vec<Step>>,
    pub(crate) on_step: Box<dyn Fn(Step) + Send + Sync>,
}

impl Trace {
    fn note(&self, step: Step) {
        #[cfg(test)]
        if let Some(seen) = &self.seen {
            seen.steps
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(step);
            (seen.on_step)(step);
        }
        #[cfg(not(test))]
        let _ = step;
    }
}

/// COM in the multithreaded apartment and Media Foundation, started on
/// this thread. Dropping it stops both; forgetting it leaks both, which
/// the close sequence does when the flush never comes. `!Send`: both are
/// per thread.
pub(crate) struct Started {
    trace: Trace,
    _per_thread: PhantomData<*const ()>,
}

/// Enters the multithreaded apartment and starts Media Foundation. Fails
/// with `Other`, having called no Media Foundation function, when the
/// thread is already in another apartment: the `Reader`'s `Send` and
/// `Sync` rest on every reader living in the multithreaded apartment.
pub(crate) fn start(_: Ready, trace: &Trace) -> Result<Started, StageError> {
    // SAFETY: no reserved pointer; a success (`S_OK` or `S_FALSE`) is paired
    // with one `CoUninitialize` on this thread.
    let entered = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if entered.is_err() {
        tracing::warn!(
            hr = format_args!("{:#010x}", entered.0),
            "CoInitializeEx failed"
        );
        return Err(other());
    }
    trace.note(Step::EnterApartment);
    // SAFETY: `Ready` proves the libraries are loaded; a success is paired
    // with one `MFShutdown` on this thread.
    if let Err(error) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
        tracing::warn!(
            hr = format_args!("{:#010x}", error.code().0),
            "MFStartup failed"
        );
        // SAFETY: pairs the successful `CoInitializeEx` above.
        unsafe { CoUninitialize() };
        trace.note(Step::LeaveApartment);
        return Err(other());
    }
    trace.note(Step::StartMediaFoundation);
    Ok(Started {
        trace: trace.clone(),
        _per_thread: PhantomData,
    })
}

impl Drop for Started {
    fn drop(&mut self) {
        // SAFETY: both pair the calls in `start`, on the same thread, after
        // every Media Foundation object of this thread was released.
        unsafe {
            let _ = MFShutdown();
            self.trace.note(Step::StopMediaFoundation);
            CoUninitialize();
        }
        self.trace.note(Step::LeaveApartment);
    }
}

/// Runs `work` on a new thread of its own with COM and Media Foundation
/// started, and waits for it. Its objects are released before both stop.
fn on_own_thread<T: Send + 'static>(
    ready: Ready,
    trace: Trace,
    bound: Duration,
    work: impl FnOnce(Ready) -> Result<T, StageError> + Send + 'static,
) -> Result<T, StageError> {
    let (answer, answered) = sync_channel(1);
    std::thread::Builder::new()
        .name(String::from("garim-capture-mf"))
        .spawn(move || {
            let done = start(ready, &trace).and_then(|started| {
                let done = work(ready);
                drop(started);
                done
            });
            let _ = answer.send(done);
        })
        .map_err(|_| other())?;
    // A thread that panicked drops `answer`: `Other` at once. One that
    // hangs (a driver stuck in `ActivateObject`) is left to finish alone.
    answered.recv_timeout(bound).map_err(|_| {
        tracing::warn!("listing the cameras did not finish within the bound");
        other()
    })?
}

// --- listing -----------------------------------------------------------------

/// The array `MFEnumDeviceSources` returns: every element left in it is
/// released, then the array is freed with `CoTaskMemFree`.
struct Listed {
    array: *mut Option<IMFActivate>,
    count: u32,
}

impl Listed {
    /// Takes every element out of the array.
    fn take_all(&self) -> Vec<IMFActivate> {
        (0..self.count)
            .filter_map(|index| {
                // SAFETY: `array` holds `count` elements (`MFEnumDeviceSources`);
                // each is taken once, leaving `None`.
                unsafe { (*self.array.add(usize::try_from(index).ok()?)).take() }
            })
            .collect()
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        drop(self.take_all());
        // SAFETY: the array was allocated by `MFEnumDeviceSources` with the
        // COM allocator, and its elements are released above.
        unsafe { CoTaskMemFree(Some(self.array.cast_const().cast())) };
    }
}

/// The video capture devices Media Foundation lists now.
fn video_sources(_: Ready) -> Result<Vec<IMFActivate>, StageError> {
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: a valid out-pointer.
    unsafe { MFCreateAttributes(&mut attributes, 1) }.map_err(|_| other())?;
    let attributes = attributes.ok_or_else(other)?;
    // SAFETY: a live attribute store; both GUIDs are static.
    unsafe {
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )
    }
    .map_err(|_| other())?;
    let (mut array, mut count) = (std::ptr::null_mut(), 0);
    // SAFETY: valid out-pointers; the array is owned by `Listed` below.
    unsafe { MFEnumDeviceSources(&attributes, &mut array, &mut count) }.map_err(|_| other())?;
    if array.is_null() {
        return Ok(Vec::new());
    }
    Ok(Listed { array, count }.take_all())
}

/// A string attribute of `source`, freed after it is copied.
fn string(source: &IMFAttributes, key: &GUID) -> Option<String> {
    let (mut value, mut length) = (PWSTR::null(), 0);
    // SAFETY: a live attribute store and valid out-pointers.
    unsafe { source.GetAllocatedString(key, &mut value, &mut length) }.ok()?;
    // SAFETY: on success `value` is a NUL-terminated string from the COM
    // allocator, freed once, right after it is copied.
    unsafe {
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast_const().cast()));
        text
    }
}

fn symbolic_link(source: &IMFAttributes) -> Option<String> {
    string(
        source,
        &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
    )
}

/// The device a listed source is: its symbolic link as the id and its
/// friendly name. `None` (the source is skipped) when the link cannot be
/// read as a string: missing, not a string, not valid UTF-16, or any other
/// read failure; an empty link is kept, with an empty id. The name is
/// empty when it cannot be read as a string (whether a name that is not
/// valid UTF-16 should rather be shown with replacement characters is
/// open: <https://github.com/ndotcom/garim/issues/189>). A value is read
/// up to its first NUL, as `find` and `is_listed` compare it.
pub(crate) fn device_of(source: &IMFAttributes) -> Option<Device> {
    Some(Device {
        id: DeviceId(symbolic_link(source)?),
        name: string(source, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_default(),
    })
}

/// The listed device whose symbolic link is `id`, compared exactly.
fn find(ready: Ready, id: &str) -> Result<IMFActivate, StageError> {
    video_sources(ready)?
        .into_iter()
        .find(|activation| symbolic_link(activation).as_deref() == Some(id))
        .ok_or(capture(CaptureErrorKind::NotFound))
}

/// Whether `id` is still listed; `Err` when listing failed.
pub(crate) fn is_listed(ready: Ready, id: &str) -> Result<bool, StageError> {
    Ok(video_sources(ready)?
        .iter()
        .any(|activation| symbolic_link(activation).as_deref() == Some(id)))
}

/// The cameras listed now, by symbolic link and friendly name, each on a
/// thread of its own. Without the gate: an empty list, and no call.
pub(crate) fn devices_with(
    gate: Option<Ready>,
    trace: Trace,
    bound: Duration,
) -> Result<Vec<Device>, StageError> {
    let Some(ready) = gate else {
        return Ok(Vec::new());
    };
    on_own_thread(ready, trace, bound, |ready| {
        Ok(video_sources(ready)?
            .iter()
            .filter_map(|activation| device_of(activation))
            .collect())
    })
}

// --- media types -----------------------------------------------------------------

/// A packed `UINT64` attribute's high and low halves: width and height, or
/// numerator and denominator.
fn pair(media_type: &IMFMediaType, key: &GUID) -> Option<(u32, u32)> {
    // SAFETY: a live media type; the key is a static GUID.
    let packed = unsafe { media_type.GetUINT64(key) }.ok()?;
    let high = u32::try_from(packed >> 32).ok()?;
    let low = u32::try_from(packed & u64::from(u32::MAX)).ok()?;
    Some((high, low))
}

fn subtype_guid(media_type: &IMFMediaType) -> Option<GUID> {
    // SAFETY: a live media type; the key is a static GUID.
    unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }.ok()
}

fn guid_of(subtype: Subtype) -> GUID {
    match subtype {
        Subtype::Nv12 => MFVideoFormat_NV12,
        Subtype::Yuy2 => MFVideoFormat_YUY2,
        Subtype::Mjpg => MFVideoFormat_MJPG,
    }
}

/// `media_type` as the choice reads it, or `None` when its subtype is not
/// NV12, YUY2 or MJPG, its size is zero or odd, or its rate has a zero
/// numerator or denominator: the frame path reads only NV12 and YUY2
/// (Motion-JPEG decoded by the reader), and 4:2:0 and 4:2:2 need even
/// sides.
pub(crate) fn native_type_of(media_type: &IMFMediaType) -> Option<NativeType> {
    let guid = subtype_guid(media_type)?;
    let subtype = [Subtype::Nv12, Subtype::Yuy2, Subtype::Mjpg]
        .into_iter()
        .find(|subtype| guid_of(*subtype) == guid)?;
    let (width, height) = pair(media_type, &MF_MT_FRAME_SIZE)?;
    if width % 2 == 1 || height % 2 == 1 {
        return None;
    }
    let size = FrameSize::new(width, height).ok()?;
    let rate = pair(media_type, &MF_MT_FRAME_RATE)?;
    fps_of(rate)?;
    Some(NativeType {
        subtype,
        size,
        rate,
    })
}

/// `media_type` as `formats` reports it: its subtype's four-character code
/// as the device states it, whatever the subtype; `None` without a size.
fn device_format_of(media_type: &IMFMediaType) -> Option<DeviceFormat> {
    let (width, height) = pair(media_type, &MF_MT_FRAME_SIZE)?;
    let size = FrameSize::new(width, height).ok()?;
    let code = subtype_guid(media_type)?.data1.to_le_bytes();
    let rates = pair(media_type, &MF_MT_FRAME_RATE)
        .and_then(fps_of)
        .map(|fps| RateRange {
            min_fps: fps,
            max_fps: fps,
        });
    Some(DeviceFormat {
        size,
        code,
        rates: rates.into_iter().collect(),
    })
}

fn first_video_stream() -> u32 {
    MF_SOURCE_READER_FIRST_VIDEO_STREAM.0.cast_unsigned()
}

/// Every native type of the first video stream, in the reader's order.
fn native_types(_: Ready, reader: &IMFSourceReader) -> Vec<IMFMediaType> {
    (0..)
        // SAFETY: a live reader; the listing ends at the first error
        // (`MF_E_NO_MORE_TYPES` when complete).
        .map_while(|index| unsafe { reader.GetNativeMediaType(first_video_stream(), index) }.ok())
        .collect()
}

/// `ActivateObject`'s error as a capture error.
fn activation_error(error: &::windows::core::Error) -> StageError {
    tracing::warn!(
        hr = format_args!("{:#010x}", error.code().0),
        "camera activation failed"
    );
    if error.code() == E_ACCESSDENIED {
        capture(CaptureErrorKind::Permission)
    } else {
        other()
    }
}

/// The formats `id` offers: the device is activated (no stream is started,
/// no sample requested), a reader lists its native types, and both are
/// released, on a thread of its own. No open guard: listing is not
/// opening (as the macOS backend's `formats`). Without the gate: `Fatal`.
pub(crate) fn formats_with(
    gate: Option<Ready>,
    id: &DeviceId,
    trace: Trace,
    bound: Duration,
) -> Result<Vec<DeviceFormat>, StageError> {
    let ready = gate.ok_or(NO_MEDIA_FOUNDATION)?;
    let id = id.0.clone();
    on_own_thread(ready, trace, bound, move |ready| {
        let activation = find(ready, &id)?;
        // SAFETY: a live activation object of a video capture device.
        let source: IMFMediaSource =
            unsafe { activation.ActivateObject() }.map_err(|error| activation_error(&error))?;
        // SAFETY: a live media source; no attributes.
        let listed = unsafe { MFCreateSourceReaderFromMediaSource(&source, None) }
            .map(|reader| native_types(ready, &reader))
            .map_err(|_| other());
        // SAFETY: the reader is released (above); the source and its
        // activation object are shut down once.
        unsafe {
            let _ = source.Shutdown();
            let _ = activation.ShutdownObject();
        }
        Ok(listed?.iter().filter_map(device_format_of).collect())
    })
}

// --- configuring the reader ----------------------------------------------------

/// Every flag `IsEqual` must report for a current type to be the one set.
const SAME_TYPE: u32 = MF_MEDIATYPE_EQUAL_MAJOR_TYPES
    | MF_MEDIATYPE_EQUAL_FORMAT_TYPES
    | MF_MEDIATYPE_EQUAL_FORMAT_DATA;

/// Whether `current` is `set`: major type, subtype and format data equal
/// (`IsEqual`). The reader keeps its converters on (ADR-0016's amendment
/// "the Windows reader keeps its converters on"), so this read-back is
/// what refuses a conversion the backend did not ask for.
pub(crate) fn is_the_type_set(set: &IMFMediaType, current: &IMFMediaType) -> bool {
    // SAFETY: two live media types.
    unsafe { current.IsEqual(set) }.is_ok_and(|equal| equal & SAME_TYPE == SAME_TYPE)
}

/// Whether `current` is the decoding asked for on the Motion-JPEG route:
/// the chosen native type's size and rate, and the subtype `asked`.
pub(crate) fn is_the_decoding_asked(
    native: &IMFMediaType,
    asked: GUID,
    current: &IMFMediaType,
) -> bool {
    let size = pair(native, &MF_MT_FRAME_SIZE);
    let rate = pair(native, &MF_MT_FRAME_RATE);
    size.is_some()
        && rate.is_some()
        && pair(current, &MF_MT_FRAME_SIZE) == size
        && pair(current, &MF_MT_FRAME_RATE) == rate
        && subtype_guid(current) == Some(asked)
}

/// Whether the decoding set on the Motion-JPEG route holds: the current
/// type is the decoding asked for, and the native type the reader runs on
/// (`native_now`) is still the chosen one.
pub(crate) fn decoding_holds(
    native: &IMFMediaType,
    asked: GUID,
    current: &IMFMediaType,
    native_now: &IMFMediaType,
) -> bool {
    is_the_decoding_asked(native, asked, current) && is_the_type_set(native, native_now)
}

/// A copy of `native` with the subtype `asked`: setting it makes the
/// reader load a decoder (Microsoft Learn, "Processing Media Data with the
/// Source Reader").
pub(crate) fn decoded_copy(
    _: Ready,
    native: &IMFMediaType,
    asked: GUID,
) -> Result<IMFMediaType, StageError> {
    // SAFETY: Media Foundation is started on this thread (`Ready` and the
    // caller's `Started`); both types are live; the key is static.
    unsafe {
        let copy = MFCreateMediaType().map_err(|_| other())?;
        native.CopyAllItems(&copy).map_err(|_| other())?;
        copy.SetGUID(&MF_MT_SUBTYPE, &asked).map_err(|_| other())?;
        Ok(copy)
    }
}

fn not_offered() -> StageError {
    capture(CaptureErrorKind::FormatNotOffered)
}

/// Sets `media_type` as the current type and reads the current type back.
fn set_and_read_back(
    reader: &IMFSourceReader,
    media_type: &IMFMediaType,
) -> Result<IMFMediaType, StageError> {
    // SAFETY: a live reader and type; the reserved pointer is null.
    unsafe { reader.SetCurrentMediaType(first_video_stream(), None, media_type) }
        .map_err(|_| not_offered())?;
    // SAFETY: a live reader.
    unsafe { reader.GetCurrentMediaType(first_video_stream()) }.map_err(|_| not_offered())
}

/// The reader's configuration: the layout samples are read by, the code
/// asked of the reader, the device's format.
pub(crate) struct Configured {
    pub(crate) layout: SampleLayout,
    pub(crate) requested_code: [u8; 4],
    pub(crate) active: ActiveFormat,
}

/// Chooses a native type for `request` and sets it (uncompressed) or its
/// decoding (Motion-JPEG, `decode`), reading every setting back.
/// `FormatNotOffered` when nothing qualifies or a read-back differs.
fn configure(
    ready: Ready,
    reader: &IMFSourceReader,
    request: &CaptureRequest,
) -> Result<Configured, StageError> {
    let natives = native_types(ready, reader);
    let (types, indices): (Vec<NativeType>, Vec<usize>) = (natives.iter().enumerate())
        .filter_map(|(index, media_type)| Some((native_type_of(media_type)?, index)))
        .unzip();
    let chosen = pick(&types, request)?;
    let (choice, native) = (types[chosen], &natives[indices[chosen]]);
    let (current, requested) = match choice.subtype {
        Subtype::Nv12 | Subtype::Yuy2 => {
            let current = set_and_read_back(reader, native)?;
            if !is_the_type_set(native, &current) {
                return Err(not_offered());
            }
            (current, choice.subtype)
        }
        Subtype::Mjpg => decode(ready, reader, native)?,
    };
    let layout = sample_layout(ready, &current).ok_or_else(not_offered)?;
    let fps = fps_of(choice.rate).unwrap_or(0.0);
    Ok(Configured {
        layout,
        requested_code: requested.code(),
        active: ActiveFormat {
            size: choice.size,
            code: choice.subtype.code(),
            min_fps: fps,
            max_fps: fps,
        },
    })
}

/// The Motion-JPEG native type first (it fixes size and rate), then a
/// copy of it as NV12, else as YUY2, so the reader loads the decoder; the
/// first accepted is read back and must be the decoding asked for.
fn decode(
    ready: Ready,
    reader: &IMFSourceReader,
    native: &IMFMediaType,
) -> Result<(IMFMediaType, Subtype), StageError> {
    if !is_the_type_set(native, &set_and_read_back(reader, native)?) {
        return Err(not_offered());
    }
    for decoded in [Subtype::Nv12, Subtype::Yuy2] {
        let asked = decoded_copy(ready, native, guid_of(decoded))?;
        let Ok(current) = set_and_read_back(reader, &asked) else {
            continue;
        };
        let current_index = MF_SOURCE_READER_CURRENT_TYPE_INDEX.0.cast_unsigned();
        // SAFETY: a live reader; the index names the native type in use.
        let native_now = unsafe { reader.GetNativeMediaType(first_video_stream(), current_index) }
            .map_err(|_| not_offered())?;
        if !decoding_holds(native, guid_of(decoded), &current, &native_now) {
            return Err(not_offered());
        }
        return Ok((current, decoded));
    }
    Err(not_offered())
}

// --- the owner thread ------------------------------------------------------------

/// What the camera's side sends the owner thread.
pub(crate) enum Command {
    /// Close, then signal `closed`.
    Close,
    /// List the devices and store whether the camera is still among them.
    CheckListed,
}

/// The camera's side of an owner thread.
pub(crate) struct Owner {
    pub(crate) commands: SyncSender<Command>,
    /// Set before `Close` is sent, so a full channel cannot hide it.
    pub(crate) close_asked: Arc<AtomicBool>,
    /// Signalled when the close sequence has ended (or the thread is gone).
    pub(crate) closed: Receiver<()>,
}

impl Owner {
    /// Asks the owner thread to close and waits up to `bound` for it to
    /// finish; on expiry the thread is left to finish on its own. Whether
    /// it finished in time. Never blocks longer than `bound`.
    pub(crate) fn close_within(&self, bound: Duration) -> bool {
        self.close_asked.store(true, Release);
        let _ = self.commands.try_send(Command::Close);
        self.closed.recv_timeout(bound).is_ok()
    }
}

/// What an owner thread is started with.
pub(crate) struct Job {
    pub(crate) ready: Ready,
    pub(crate) id: String,
    pub(crate) request: CaptureRequest,
    pub(crate) shared: Arc<Shared>,
    pub(crate) guard: Option<OpenGuard>,
    pub(crate) listed: Arc<AtomicBool>,
    pub(crate) inbox: Receiver<Command>,
    pub(crate) close_asked: Arc<AtomicBool>,
    pub(crate) answer: SyncSender<Result<Configured, StageError>>,
    pub(crate) closed: SyncSender<()>,
    pub(crate) trace: Trace,
    /// Opens with this reader and configuration instead of a device.
    #[cfg(test)]
    pub(crate) scripted: Option<(Requester, Configured)>,
}

/// What close releases, as far as open got.
pub(crate) struct Parts {
    pub(crate) shared: Arc<Shared>,
    pub(crate) activation: Option<IMFActivate>,
    pub(crate) source: Option<IMFMediaSource>,
}

/// The owner thread's body: start, open, answer, serve, close.
pub(crate) fn serve(mut job: Job) {
    let started = match start(job.ready, &job.trace) {
        Ok(started) => started,
        Err(error) => {
            let _ = job.answer.send(Err(error));
            return;
        }
    };
    let mut parts = Parts {
        shared: Arc::clone(&job.shared),
        activation: None,
        source: None,
    };
    // A panic while opening becomes `Other` and still runs the close
    // sequence, so no reader outlives `MFShutdown`.
    let built = catch_unwind(AssertUnwindSafe(|| open_for(&mut job, &mut parts)))
        .unwrap_or_else(|_| Err(other()));
    match built {
        Err(error) => {
            close(parts, started, job.guard, FLUSH_BOUND, &job.trace);
            let _ = job.answer.send(Err(error));
        }
        Ok(configured) => {
            let _ = job.answer.send(Ok(configured));
            serve_until_closed(&job);
            close(parts, started, job.guard, FLUSH_BOUND, &job.trace);
        }
    }
    let _ = job.closed.try_send(());
}

/// `build` for `job`, or in tests the scripted reader it carries.
fn open_for(job: &mut Job, parts: &mut Parts) -> Result<Configured, StageError> {
    #[cfg(test)]
    if let Some((requester, configured)) = job.scripted.take() {
        parts.shared.put_reader(requester);
        return Ok(configured);
    }
    build(job.ready, &job.id, &job.request, parts)
}

/// Serves "still listed?" until asked to close or every sender is gone. A
/// panic here is caught, so the close sequence still runs after it.
pub(crate) fn serve_until_closed(job: &Job) {
    if catch_unwind(AssertUnwindSafe(|| wait_for_close(job))).is_err() {
        tracing::warn!("panic while serving the camera; closing it");
    }
}

fn wait_for_close(job: &Job) {
    while !job.close_asked.load(Acquire) {
        match job.inbox.recv() {
            Ok(Command::CheckListed) => {
                job.trace.note(Step::CheckListed);
                if let Ok(listed) = is_listed(job.ready, &job.id) {
                    job.listed.store(listed, Release);
                }
            }
            Ok(Command::Close) | Err(_) => return,
        }
    }
}

/// Open on the owner thread: activate,
/// create the asynchronous reader with converters on (ADR-0016's
/// amendment), configure it, put it in the slot, request the first sample.
fn build(
    ready: Ready,
    id: &str,
    request: &CaptureRequest,
    parts: &mut Parts,
) -> Result<Configured, StageError> {
    let activation = find(ready, id)?;
    parts.activation = Some(activation.clone());
    // SAFETY: a live activation object of a video capture device.
    let source: IMFMediaSource =
        unsafe { activation.ActivateObject() }.map_err(|error| activation_error(&error))?;
    parts.source = Some(source.clone());
    let callback: IMFSourceReaderCallback = Callback(Arc::clone(&parts.shared)).into();
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: a valid out-pointer.
    unsafe { MFCreateAttributes(&mut attributes, 1) }.map_err(|_| other())?;
    let attributes = attributes.ok_or_else(other)?;
    // SAFETY: a live store; the callback is a live COM object the store
    // keeps a reference to.
    unsafe { attributes.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback) }
        .map_err(|_| other())?;
    // SAFETY: a live source and attribute store.
    let reader = unsafe { MFCreateSourceReaderFromMediaSource(&source, &attributes) }
        .map_err(|_| other())?;
    let configured = configure(ready, &reader, request)?;
    parts.shared.set_layout(configured.layout);
    parts.shared.put_reader(Requester::Reader(Reader(reader)));
    if !parts.shared.request_next() {
        return Err(other());
    }
    Ok(configured)
}

/// The close sequence. The reader is taken out of its slot before `Flush`,
/// under the lock every request is made under, so no request follows the
/// flush; `Flush` "cancels all pending sample requests" (Microsoft Learn,
/// `IMFSourceReader::Flush`). Leaks the reader, the
/// source, the activation object, Media Foundation, the apartment and the
/// guard when `OnFlush` does not come within `bound`, or the flush fails
/// while a read is outstanding or a callback is running.
pub(crate) fn close(
    parts: Parts,
    started: Started,
    guard: Option<OpenGuard>,
    bound: Duration,
    trace: &Trace,
) {
    let Parts {
        shared,
        activation,
        source,
    } = parts;
    shared.closing.store(true, Release);
    drop(shared.take_publisher());
    trace.note(Step::TakePublisher);
    let reader = shared.take_reader();
    trace.note(Step::TakeReader);
    // A refused `Flush` leaks only while a read is outstanding or a
    // callback is still running: with neither, nothing can still use the
    // reader (after `lose`, say, when an unplugged camera refuses the
    // flush).
    let flushed = reader.as_ref().is_none_or(|reader| {
        trace.note(Step::Flush);
        match reader.flush() {
            Ok(()) => shared.wait_flushed(bound),
            Err(_) => !shared.pending() && shared.in_callback() == 0,
        }
    });
    if !flushed {
        tracing::warn!("the camera did not flush in time; its objects are leaked, not shut down");
        trace.note(Step::Leak);
        std::mem::forget((reader, source, activation, started, guard));
        return;
    }
    if let Some(reader) = reader {
        drop(reader);
        trace.note(Step::ReleaseReader);
    }
    if let Some(source) = source {
        // SAFETY: a live source, shut down once, its reader released.
        let _ = unsafe { source.Shutdown() };
        trace.note(Step::ShutDownSource);
    }
    if let Some(activation) = activation {
        // SAFETY: the live activation object that made the source.
        let _ = unsafe { activation.ShutdownObject() };
        trace.note(Step::ShutDownActivation);
    }
    drop(started);
    drop(guard);
    trace.note(Step::ReleaseGuard);
}
