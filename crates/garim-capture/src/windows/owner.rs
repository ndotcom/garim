// SPDX-License-Identifier: GPL-3.0-or-later
//! The threads that call Media Foundation: one owner thread per open
//! camera, and a short-lived thread per listing.
//!
//! Each runs in the multithreaded apartment with Media Foundation started
//! on it, and stops both itself, so the caller's thread
//! and its apartment are never touched. The owner thread opens the camera,
//! answers `open`, serves the timeout hook's "still listed?" requests, runs
//! every reopen (`reopen.rs`), and closes in this order: the publisher
//! first (receivers wake at once), then the session stopped and its reader
//! taken out of its slot, its flush and the wait until the flush has come
//! and none of its callbacks runs, then release and shut-down; if that
//! wait does not end within its bound, everything is leaked instead (never
//! a use after shut-down). Waiting for the running callbacks as well as
//! for `OnFlush` is Garim's own: no project read waits for a flush at all,
//! and Microsoft does not say a callback already running has returned when
//! `OnFlush` comes. The process's one-camera guard is held until that
//! sequence ends, and is leaked with the rest; a reopen keeps it.
//!
//! Every function that calls Media Foundation takes the gate's [`Ready`].
//! Logs carry status codes only: never a symbolic link or a name.

use std::marker::PhantomData;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::SeqCst;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
#[cfg(test)]
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use ::windows::Win32::Foundation::E_ACCESSDENIED;
use ::windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaSource, IMFMediaType, IMFSourceReader,
    IMFSourceReaderCallback, IMFSourceReaderEx, IMFTransform, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_E_ATTRIBUTENOTFOUND,
    MF_MEDIATYPE_EQUAL_FORMAT_DATA, MF_MEDIATYPE_EQUAL_FORMAT_TYPES,
    MF_MEDIATYPE_EQUAL_MAJOR_TYPES, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_GEOMETRIC_APERTURE, MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_PAN_SCAN_APERTURE,
    MF_MT_SAMPLE_SIZE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_YUV_MATRIX,
    MF_SOURCE_READER_ASYNC_CALLBACK, MF_SOURCE_READER_CURRENT_TYPE_INDEX,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_VERSION, MF_XVP_DISABLE_FRC, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFNominalRange_16_235,
    MFSTARTUP_LITE, MFShutdown, MFStartup, MFT_CATEGORY_VIDEO_PROCESSOR, MFVideoArea,
    MFVideoFormat_MJPG, MFVideoFormat_NV12, MFVideoFormat_YUY2,
};
use ::windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use ::windows::core::{GUID, Interface, PWSTR};
use garim_core::{CaptureErrorKind, FrameSize, Recovery, Stage, StageError};

use super::available::Ready;
use super::callback::{Callback, Reader, Requester, Session, Shared};
use super::clock::capture_now;
use super::reopen::{Reopen, cause_of, rank, reopen_acts};
use super::types::{SampleLayout, native_matrix, sample_layout};
use crate::capture::{
    ActiveFormat, CaptureRequest, Device, DeviceFormat, DeviceId, RateRange, ReopenCause, WhenGone,
};
use crate::choose::media_foundation::{NativeType, Plan, Subtype, fps_of, plan};
use crate::convert::ColourRange;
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
    /// The start of each pass of a reopen run, before the drop's flag is
    /// read.
    Reopen,
    /// A reopen's drain held: the flush came and no callback runs.
    Drained,
    /// A reopen advanced the session and reset the receivers.
    Reset,
    /// A reopen is about to list the devices to look its device up.
    LookUp,
    /// A refused flush with no read outstanding begins its wait for the
    /// session's running callbacks.
    Idle,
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
        tracing::warn!(hr = ?entered, "CoInitializeEx failed");
        return Err(other());
    }
    trace.note(Step::EnterApartment);
    // SAFETY: `Ready` proves the libraries are loaded; a success is paired
    // with one `MFShutdown` on this thread.
    if let Err(error) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
        tracing::warn!(hr = ?error.code(), "MFStartup failed");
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
struct SourceArray {
    array: *mut Option<IMFActivate>,
    count: u32,
}

impl SourceArray {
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

impl Drop for SourceArray {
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
    // SAFETY: valid out-pointers; the array is owned by `SourceArray` below.
    unsafe { MFEnumDeviceSources(&attributes, &mut array, &mut count) }.map_err(|_| other())?;
    if array.is_null() {
        return Ok(Vec::new());
    }
    Ok(SourceArray { array, count }.take_all())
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
/// up to its first NUL, as `choose` compares it.
pub(crate) fn device_of(source: &IMFAttributes) -> Option<Device> {
    Some(Device {
        id: DeviceId(symbolic_link(source)?),
        name: string(source, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME).unwrap_or_default(),
    })
}

/// A device the listing found, with the object that activates it (`None`
/// only in tests, which activate nothing).
pub(crate) struct Listed {
    pub(crate) device: Device,
    pub(crate) activation: Option<IMFActivate>,
}

/// The video capture devices Media Foundation lists now, in its order, each
/// whose link reads as a string (`device_of`). The one listing behind
/// `devices`, `default_device`, `formats`, the listing check and a reopen,
/// so "try again" and a fresh start open the same camera.
// Media Foundation's listing did not contain Garim Camera (a DirectShow
// filter) when measured for an ARM64 process on Windows 11 on ARM, build
// 26300 (#148; not measured: an emulated x64 process, other builds). A
// Media Foundation virtual camera of Garim's would have to be left out here
// by its link.
pub(crate) fn listed(ready: Ready) -> Result<Vec<Listed>, StageError> {
    Ok(video_sources(ready)?
        .into_iter()
        .filter_map(|activation| {
            Some(Listed {
                device: device_of(&activation)?,
                activation: Some(activation),
            })
        })
        .collect())
}

/// The device a look-up opens: the one whose link is `id`, compared
/// exactly; else, for `Some(ReopenCause::User)` only, the first listed (what a
/// fresh start opens, `Capture::default_device`); else none. `None` as the
/// cause is the open's, the listing check's and a reopen's under
/// `WhenGone::NotFound` (`choosing_cause`): never another device. The
/// fallback cannot open Garim's own camera today: Garim Camera on Windows
/// is a DirectShow filter, which Media Foundation does not list
/// ("DirectShow virtual cameras are not supported by MediaFoundation",
/// Chromium `media/capture/video/win/video_capture_device_factory_win.cc`
/// L1190-1192 at 7d89ae6). A Media Foundation virtual camera of Garim's
/// would be listed, so #148's rule must hold in `listed` before one ships.
pub(crate) fn choose(
    mut listed: Vec<Listed>,
    id: &str,
    cause: Option<ReopenCause>,
) -> Option<Listed> {
    let same = listed.iter().position(|found| found.device.id.0 == id);
    let first = (cause == Some(ReopenCause::User) && !listed.is_empty()).then_some(0);
    Some(listed.swap_remove(same.or(first)?))
}

/// The cause a reopen's look-up chooses with: under
/// `WhenGone::OpenDefault` the strongest cause of the pass, so a user's
/// request (also one merged into another's pass) may open the camera a
/// fresh start would open when its own is gone; under
/// `WhenGone::NotFound` none, so no other camera is ever chosen.
pub(crate) fn choosing_cause(when_gone: WhenGone, strongest: ReopenCause) -> Option<ReopenCause> {
    match when_gone {
        WhenGone::OpenDefault => Some(strongest),
        WhenGone::NotFound => None,
    }
}

/// The listed device whose symbolic link is `id`, to activate.
fn find(ready: Ready, id: &str) -> Result<IMFActivate, StageError> {
    choose(listed(ready)?, id, None)
        .and_then(|found| found.activation)
        .ok_or(capture(CaptureErrorKind::NotFound))
}

/// The cameras listed now, by symbolic link and friendly name, each on a
/// thread of its own. Without the gate: `NO_MEDIA_FOUNDATION` (`Fatal`),
/// and no call, so that a missing system feature is not read as "no
/// camera".
pub(crate) fn devices_with(
    gate: Option<Ready>,
    trace: Trace,
    bound: Duration,
) -> Result<Vec<Device>, StageError> {
    let ready = gate.ok_or(NO_MEDIA_FOUNDATION)?;
    on_own_thread(ready, trace, bound, |ready| {
        Ok(listed(ready)?
            .into_iter()
            .map(|found| found.device)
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
    tracing::warn!(hr = ?error.code(), "camera activation failed");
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

/// The native type the reader runs on now.
fn native_in_use(reader: &IMFSourceReader) -> Result<IMFMediaType, StageError> {
    let current_index = MF_SOURCE_READER_CURRENT_TYPE_INDEX.0.cast_unsigned();
    // SAFETY: a live reader; the index names the native type in use.
    unsafe { reader.GetNativeMediaType(first_video_stream(), current_index) }
        .map_err(|_| not_offered())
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
/// asked of the reader, the device's format, and whether the reader's video
/// processor scales the pictures.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Configured {
    pub(crate) layout: SampleLayout,
    pub(crate) requested_code: [u8; 4],
    pub(crate) active: ActiveFormat,
    pub(crate) scaled: bool,
}

/// The mode a scaled session opens: remembered across the two builds of
/// one open.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ScaledMode {
    /// The camera's native type the reader runs on.
    pub(crate) native: NativeType,
    /// The size the video processor is asked to deliver.
    pub(crate) ask: FrameSize,
}

/// What a build made.
#[derive(Debug)]
pub(crate) enum Built {
    /// A reader configured and in its slot.
    Ready(Configured),
    /// Nothing is left open: the camera needs the video processor, which a
    /// reader has only when it is created with it; the owner builds once
    /// more with this mode.
    NeedsScaling(ScaledMode),
}

/// Chooses a native type for `request` and sets it (uncompressed) or its
/// decoding (Motion-JPEG, `decode`), reading every setting back; or, when
/// no type crops to the output, answers `NeedsScaling` with nothing set on
/// `reader`. With `scaled` (a reader made with the video processor), the
/// plan must be that same mode, which `scale` then sets.
/// `FormatNotOffered` when nothing qualifies, a read-back differs, or the
/// plan is not the mode `scaled` names (a reader made with the processor
/// never runs a camera natively).
fn configure(
    ready: Ready,
    reader: &IMFSourceReader,
    request: &CaptureRequest,
    scaled: Option<ScaledMode>,
) -> Result<Built, StageError> {
    let natives = native_types(ready, reader);
    let (types, indices): (Vec<NativeType>, Vec<usize>) = (natives.iter().enumerate())
        .filter_map(|(index, media_type)| Some((native_type_of(media_type)?, index)))
        .unzip();
    match checked_plan(plan(&types, request)?, &types, scaled)? {
        Checked::Native(chosen) => {
            native_configured(ready, reader, types[chosen], &natives[indices[chosen]])
                .map(Built::Ready)
        }
        Checked::NeedsScaling(mode) => Ok(Built::NeedsScaling(mode)),
        Checked::Scaled(native) => match scaled {
            Some(mode) => scale(ready, reader, &natives[indices[native]], mode).map(Built::Ready),
            None => Err(not_offered()),
        },
    }
}

/// What a reader does with a plan.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Checked {
    /// The native type at this index, set as it is, on a reader made
    /// without the video processor.
    Native(usize),
    /// Nothing is set: the reader has no video processor, and this mode
    /// needs it.
    NeedsScaling(ScaledMode),
    /// The native type at this index, scaled by the reader's video
    /// processor to the mode the reader was made for.
    Scaled(usize),
}

/// The plan as a reader made with (`scaled`) or without the video
/// processor may run it. `FormatNotOffered` when a reader made with the
/// processor gets a native plan (it never runs a camera natively), or a
/// scaled plan of another native type or another size than the mode it was
/// made for, or when the plan names no type of `types`.
pub(crate) fn checked_plan(
    plan: Plan,
    types: &[NativeType],
    scaled: Option<ScaledMode>,
) -> Result<Checked, StageError> {
    let native_of = |index: usize| types.get(index).copied().ok_or_else(not_offered);
    match (plan, scaled) {
        (Plan::Native(chosen), None) => native_of(chosen).map(|_| Checked::Native(chosen)),
        (Plan::Scaled { native, ask }, None) => Ok(Checked::NeedsScaling(ScaledMode {
            native: native_of(native)?,
            ask,
        })),
        (Plan::Scaled { native, ask }, Some(mode))
            if native_of(native)? == mode.native && ask == mode.ask =>
        {
            Ok(Checked::Scaled(native))
        }
        (_, Some(_)) => Err(not_offered()),
    }
}

/// Sets the chosen native type `choice` (`native`), or its decoding, as
/// the reader's current type, reading it back.
fn native_configured(
    ready: Ready,
    reader: &IMFSourceReader,
    choice: NativeType,
    native: &IMFMediaType,
) -> Result<Configured, StageError> {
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
        scaled: false,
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
        let native_now = native_in_use(reader)?;
        if !decoding_holds(native, guid_of(decoded), &current, &native_now) {
            return Err(not_offered());
        }
        return Ok((current, decoded));
    }
    Err(not_offered())
}

// --- scaling by the Source Reader's video processor (ADR-0017) ------------------

/// The three apertures a native type may state.
const APERTURES: [GUID; 3] = [
    MF_MT_MINIMUM_DISPLAY_APERTURE,
    MF_MT_GEOMETRIC_APERTURE,
    MF_MT_PAN_SCAN_APERTURE,
];

/// Whether every aperture `native` states is its whole frame: absent, or a
/// 16-byte `MFVideoArea` with both offsets zero (value and fraction) and
/// its area the type's `MF_MT_FRAME_SIZE`. Any other value refuses. Which
/// rectangle the video processor fits when an aperture is smaller than the
/// frame was not measured (every type measured had none, or the whole
/// frame), so such a mode is refused rather than scaled on a guess. No other
/// Media Foundation capturer looked at reads apertures (GStreamer's
/// `gstmfutils.cpp` only prints them).
pub(crate) fn whole_frame_apertures(native: &IMFMediaType) -> bool {
    let Some(frame) = pair(native, &MF_MT_FRAME_SIZE) else {
        return false;
    };
    APERTURES
        .iter()
        .all(|key| aperture_is_whole(native, key, frame))
}

fn aperture_is_whole(media_type: &IMFMediaType, key: &GUID, (width, height): (u32, u32)) -> bool {
    const AREA: usize = size_of::<MFVideoArea>();
    // SAFETY: a live media type; the key is a static GUID.
    match unsafe { media_type.GetBlobSize(key) } {
        Err(error) => error.code() == MF_E_ATTRIBUTENOTFOUND,
        Ok(length) if usize::try_from(length).ok() != Some(AREA) => false,
        Ok(_) => {
            let mut bytes = [0_u8; AREA];
            // SAFETY: a live media type; the buffer holds the blob's length.
            if unsafe { media_type.GetBlob(key, &mut bytes, None) }.is_err() {
                return false;
            }
            // `MFOffset` x and y (fraction, then value), then the area's
            // `cx` and `cy`, little-endian.
            let (offsets, area) = bytes.split_at(8);
            let mut sides =
                (area.as_chunks::<4>().0.iter()).map(|side| i64::from(i32::from_le_bytes(*side)));
            offsets.iter().all(|byte| *byte == 0)
                && sides.next() == Some(i64::from(width))
                && sides.next() == Some(i64::from(height))
        }
    }
}

/// The type the video processor is asked for: a copy of `native` as NV12
/// at `ask` with the nominal range 16..235, without the items that describe
/// the native buffer (default stride, sample size, the three apertures).
/// It is set after the native type (`set_scaled_types`). Copying all
/// items and changing subtype, size and range was accepted by the reader
/// for NV12, YUY2 and Motion-JPEG native types with the native type set
/// as a current type (measured on Windows 11 build 26300, ARM64, files as
/// sources); with the native type set through `SetNativeMediaType` only
/// NV12 native types were measured (on a Logitech C922). The range is
/// asked as Chromium
/// asks it on its converted sink type
/// (`media/capture/video/win/video_capture_device_mf_win.cc`).
pub(crate) fn scaled_copy(
    _: Ready,
    native: &IMFMediaType,
    ask: FrameSize,
) -> Result<IMFMediaType, StageError> {
    let size = (u64::from(ask.width()) << 32) | u64::from(ask.height());
    // SAFETY: Media Foundation is started on this thread (`Ready` and the
    // caller's `Started`); both types are live; every key is static.
    unsafe {
        let copy = MFCreateMediaType().map_err(|_| other())?;
        native.CopyAllItems(&copy).map_err(|_| other())?;
        copy.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)
            .map_err(|_| other())?;
        copy.SetUINT64(&MF_MT_FRAME_SIZE, size)
            .map_err(|_| other())?;
        let range = MFNominalRange_16_235.0.cast_unsigned();
        copy.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, range)
            .map_err(|_| other())?;
        for key in [MF_MT_DEFAULT_STRIDE, MF_MT_SAMPLE_SIZE]
            .iter()
            .chain(&APERTURES)
        {
            // An item the native type did not have is not an error.
            let _ = copy.DeleteItem(key);
        }
        Ok(copy)
    }
}

/// Whether the scaling set holds: the current type is NV12 at `ask`, at
/// the native type's rate, labelled 16..235; and the native type the
/// reader runs on (`native_now`) is still `native`.
pub(crate) fn scaling_holds(
    native: &IMFMediaType,
    ask: FrameSize,
    current: &IMFMediaType,
    native_now: &IMFMediaType,
) -> bool {
    // SAFETY: a live media type; the key is a static GUID.
    let range = unsafe { current.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) }.ok();
    let rate = pair(native, &MF_MT_FRAME_RATE);
    subtype_guid(current) == Some(MFVideoFormat_NV12)
        && pair(current, &MF_MT_FRAME_SIZE) == Some((ask.width(), ask.height()))
        && rate.is_some()
        && pair(current, &MF_MT_FRAME_RATE) == rate
        && range.map(u32::cast_signed) == Some(MFNominalRange_16_235.0)
        && is_the_type_set(native, native_now)
}

/// The most transforms looked at: a camera chain measured had at most two
/// (decoder, processor); the bound only keeps a reader that never refuses
/// an index from looping.
const MAX_TRANSFORMS: usize = 8;

/// The video processor in `reader`'s chain for the first video stream
/// (`IMFSourceReaderEx::GetTransformForStream`, read until it refuses an
/// index, at most `MAX_TRANSFORMS`), or `None`: the reader is not
/// `IMFSourceReaderEx`, or no transform of that category is in the chain.
/// Microsoft's page for the call advises: "To avoid losing any data, you
/// should drain the source reader before calling this method." It is
/// called while the session is built, before its first `ReadSample`, so
/// there is nothing to drain. The transform is used only for its
/// attributes: the same page forbids setting its types or processing
/// data through it.
fn processor_of(reader: &IMFSourceReader) -> Option<IMFTransform> {
    let extended = reader.cast::<IMFSourceReaderEx>().ok()?;
    for index in (0_u32..).take(MAX_TRANSFORMS) {
        let mut category = GUID::zeroed();
        let mut transform: Option<IMFTransform> = None;
        // SAFETY: a live reader; both out-pointers are valid locals.
        let listed = unsafe {
            extended.GetTransformForStream(
                first_video_stream(),
                index,
                Some(&raw mut category),
                &mut transform,
            )
        };
        if listed.is_err() {
            return None;
        }
        if category == MFT_CATEGORY_VIDEO_PROCESSOR {
            return transform;
        }
    }
    None
}

/// Switches the processor's frame-rate conversion off
/// (`MF_XVP_DISABLE_FRC`; Microsoft Learn: "By default, the video
/// processor will convert the frame rate to match the output media type",
/// set on the transform's attributes "before streaming begins"; Chromium
/// sets it on its own processor,
/// `media/gpu/windows/mf_video_processor_accelerator.cc`). With conversion
/// on, the processor hands out pictures the camera did not take (measured
/// on a Logitech C922, Windows 11 build 26300, ARM64: 30 a second from a
/// camera delivering 4.9 under long exposure), and a frame's capture time
/// is its arrival (ADR-0017): one capture would count as several.
/// Here the attribute is set on the reader's own processor, after its
/// types are set, which Microsoft's pages do not describe (Chromium sets
/// it on its own processor before the types); it was measured to take
/// effect on the C922 at one size (1000x562).
/// `FormatNotOffered` when the processor has no attribute store or
/// refuses the attribute. The value is not read back: that would read the
/// store just written and prove nothing about the frames.
/// Limit: a chain the reader rebuilds without reporting a type change
/// cannot be seen from the callback and would convert the frame rate
/// again (looked at on one camera). The cost would be capture times off by
/// up to one camera frame interval and one capture counted as several,
/// never a picture that was not checked.
pub(crate) fn keep_the_cameras_frames(processor: &IMFTransform) -> Result<(), StageError> {
    // SAFETY: a live transform; the key is static.
    unsafe {
        let attributes = processor.GetAttributes().map_err(|_| not_offered())?;
        attributes
            .SetUINT32(&MF_XVP_DISABLE_FRC, 1)
            .map_err(|_| not_offered())
    }
}

/// Sets `mode` on a reader made with the video processor (`native` is the
/// native type of `mode.native`) and reads it back.
fn scale(
    ready: Ready,
    reader: &IMFSourceReader,
    native: &IMFMediaType,
    mode: ScaledMode,
) -> Result<Configured, StageError> {
    let (current, native_now) = set_scaled_types(ready, reader, native, mode.ask)?;
    scaled_configured(ready, reader, native, mode, &current, &native_now)
}

/// The native type first, through `IMFSourceReaderEx::SetNativeMediaType`,
/// which sets the type the source produces and adds no transform
/// (Microsoft Learn: it "enables the application to choose the device
/// format before decoders and other transforms are added"); then the
/// scaled copy. Set as a current type instead, the native type is
/// abandoned once a scaled type follows: on a Logitech C922 (Windows 11
/// build 26300, ARM64) the reader then ran the camera at Motion-JPEG
/// 640x480 and delivered the asked size with that 4:3 picture
/// pillarboxed. OrbbecSDK_v2 (`WmfUvcDevicePort.cpp`) and tatolab/streamlib
/// (`media_foundation_camera_capture/mod.rs`) set the native type the same
/// way before the output type.
/// The current type and the native type in use, read back.
/// `FormatNotOffered` when a native type's apertures are not its whole
/// frame, the reader is not `IMFSourceReaderEx`, or a call or a
/// read-back fails.
fn set_scaled_types(
    ready: Ready,
    reader: &IMFSourceReader,
    native: &IMFMediaType,
    ask: FrameSize,
) -> Result<(IMFMediaType, IMFMediaType), StageError> {
    if !whole_frame_apertures(native) {
        return Err(not_offered());
    }
    let extended = reader
        .cast::<IMFSourceReaderEx>()
        .map_err(|_| not_offered())?;
    // SAFETY: a live reader and type.
    let flags = unsafe { extended.SetNativeMediaType(first_video_stream(), native) }
        .map_err(|_| not_offered())?;
    let native_now = native_in_use(reader)?;
    if !is_the_type_set(native, &native_now) {
        return Err(not_offered());
    }
    // SAFETY: a live reader.
    let current_is_native = unsafe { reader.GetCurrentMediaType(first_video_stream()) }
        .is_ok_and(|current| is_the_type_set(native, &current));
    // The flags gate nothing: 0x10 and 0x20 are the reader's native- and
    // current-type-changed bits (`MF_SOURCE_READER_FLAG`); the C922
    // returned 0x30. The current type is overwritten by the scaled copy
    // below, so it is only recorded here.
    tracing::debug!(
        flags,
        current_is_native,
        "the native type of a scaled session is set"
    );
    let asked = scaled_copy(ready, native, ask)?;
    let current = set_and_read_back(reader, &asked)?;
    Ok((current, native_in_use(reader)?))
}

/// The configuration of a scaled session, once the read-back holds, the
/// processor is in the chain and its frame-rate conversion is switched
/// off (`keep_the_cameras_frames`): a reader without the processor accepts
/// and labels a nominal range it does not convert (measured on Windows 11
/// build 26300, ARM64, files as sources), so the label alone proves
/// nothing. The matrix is the camera mode's (`native_matrix`); the device's
/// format is reported as the device runs it.
fn scaled_configured(
    ready: Ready,
    reader: &IMFSourceReader,
    native: &IMFMediaType,
    mode: ScaledMode,
    current: &IMFMediaType,
    native_now: &IMFMediaType,
) -> Result<Configured, StageError> {
    if !scaling_holds(native, mode.ask, current, native_now) {
        return Err(not_offered());
    }
    let processor = processor_of(reader).ok_or_else(not_offered)?;
    keep_the_cameras_frames(&processor)?;
    let mut layout = sample_layout(ready, current).ok_or_else(not_offered)?;
    if layout.size != mode.ask || layout.range != ColourRange::Limited {
        return Err(not_offered());
    }
    // SAFETY: a live media type; the key is a static GUID.
    let stated = unsafe { native.GetUINT32(&MF_MT_YUV_MATRIX) }.ok();
    layout.matrix = Some(native_matrix(stated, mode.native.size.height()));
    let fps = fps_of(mode.native.rate).unwrap_or(0.0);
    Ok(Configured {
        layout,
        requested_code: *b"NV12",
        active: ActiveFormat {
            size: mode.native.size,
            code: mode.native.subtype.code(),
            min_fps: fps,
            max_fps: fps,
        },
        scaled: true,
    })
}

/// The attribute store a reader is created with: the callback, and with
/// `processor` also `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`. A
/// reader made without it refuses every size change
/// (`MF_E_TOPO_CODEC_NOT_FOUND` or `MF_E_INVALIDMEDIATYPE`); with it, a
/// type asked at the native size inserts no transform (both measured on
/// Windows 11 build 26300, ARM64, files as sources). A camera that has a
/// mode cropping to the output gets the store with the callback alone.
pub(crate) fn reader_attributes(
    _: Ready,
    callback: &IMFSourceReaderCallback,
    processor: bool,
) -> Result<IMFAttributes, StageError> {
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: a valid out-pointer.
    unsafe { MFCreateAttributes(&mut attributes, 1 + u32::from(processor)) }
        .map_err(|_| other())?;
    let attributes = attributes.ok_or_else(other)?;
    // SAFETY: a live store; the callback is a live COM object the store
    // keeps a reference to.
    unsafe { attributes.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, callback) }
        .map_err(|_| other())?;
    if processor {
        let advanced = &MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING;
        // SAFETY: a live store; the key is static.
        unsafe { attributes.SetUINT32(advanced, 1) }.map_err(|_| other())?;
    }
    Ok(attributes)
}

// --- the owner thread ------------------------------------------------------------

/// What the camera's side sends the owner thread.
pub(crate) enum Command {
    /// Close, then signal `closed`.
    Close,
    /// List the devices and store whether the camera is still among them.
    CheckListed,
    /// Wakes the owner to read the reopen request; the owner reads it after
    /// every command, so a wake a full channel refused loses nothing.
    Reopen,
}

/// The camera's side of an owner thread.
pub(crate) struct Owner {
    pub(crate) commands: SyncSender<Command>,
    /// Set before `Close` is sent, so a full channel cannot hide it; the
    /// camera's drop sets it first of all. Also `Shared`'s and `Reopen`'s
    /// `closed`.
    pub(crate) close_asked: Arc<AtomicBool>,
    /// Signalled when the close sequence has ended (or the thread is gone).
    pub(crate) closed: Receiver<()>,
}

impl Owner {
    /// Asks the owner thread to close and waits up to `bound` for it to
    /// finish; on expiry the thread is left to finish on its own. Whether
    /// it finished in time. Never blocks longer than `bound`.
    pub(crate) fn close_within(&self, bound: Duration) -> bool {
        self.close_asked.store(true, SeqCst);
        let _ = self.commands.try_send(Command::Close);
        self.closed.recv_timeout(bound).is_ok()
    }
}

/// The devices listed now (the product's is [`listed`]).
pub(crate) type Listing = Box<dyn Fn(Ready) -> Result<Vec<Listed>, StageError> + Send>;

/// What a session builder is handed for one device.
pub(crate) struct Fresh<'a> {
    pub(crate) ready: Ready,
    pub(crate) found: Listed,
    /// The owner's callback object over the new session's cells.
    pub(crate) callback: Callback,
    /// The new session's number, to put beside its reader in the slot.
    pub(crate) session: u64,
    pub(crate) request: &'a CaptureRequest,
    /// The camera's drop has begun.
    pub(crate) closed: &'a AtomicBool,
    /// The mode an earlier build of this open found needs scaling: the
    /// reader is made with the video processor and opens that mode.
    pub(crate) scaled: Option<ScaledMode>,
}

/// From a found device to a configured reader in the slot, with no sample
/// requested, or to `Built::NeedsScaling` with nothing left open (the
/// product's is `build_session`). What it builds and keeps is recorded in
/// the parts, so whatever it returns can be released.
pub(crate) type BuildSession =
    Box<dyn FnMut(&mut Parts, Fresh<'_>) -> Result<Built, StageError> + Send>;

/// The owner thread's seams: what touches the system when a device is
/// looked up and built, and the drain's bound.
pub(crate) struct Seams {
    pub(crate) listing: Listing,
    pub(crate) build: BuildSession,
    pub(crate) flush_bound: Duration,
}

impl Seams {
    pub(crate) fn product() -> Seams {
        Seams {
            listing: Box::new(listed),
            build: Box::new(build_session),
            flush_bound: FLUSH_BOUND,
        }
    }
}

/// What an owner thread is started with.
pub(crate) struct Job {
    pub(crate) ready: Ready,
    /// The link of the device open now; a reopen that fell back to another
    /// device updates it, so the listing check asks for that one.
    pub(crate) id: String,
    pub(crate) request: CaptureRequest,
    pub(crate) shared: Arc<Shared>,
    pub(crate) guard: Option<OpenGuard>,
    /// Whether the device is still listed; shared with the timeout hook.
    pub(crate) listed: Arc<AtomicBool>,
    pub(crate) inbox: Receiver<Command>,
    pub(crate) close_asked: Arc<AtomicBool>,
    pub(crate) answer: SyncSender<Result<Configured, StageError>>,
    pub(crate) closed: SyncSender<()>,
    pub(crate) trace: Trace,
    pub(crate) reopen: Arc<Reopen>,
    pub(crate) seams: Seams,
}

/// What close and a reopen release, as far as the build got.
pub(crate) struct Parts {
    pub(crate) shared: Arc<Shared>,
    /// The session whose reader is in the slot, or was last.
    pub(crate) session: Option<Arc<Session>>,
    /// A reader taken out of the slot and not yet released: kept here so
    /// the close sequence sees a drain a panic cut short.
    pub(crate) draining: Option<Requester>,
    pub(crate) activation: Option<IMFActivate>,
    pub(crate) source: Option<IMFMediaSource>,
}

impl Parts {
    pub(crate) fn new(shared: Arc<Shared>) -> Parts {
        Parts {
            shared,
            session: None,
            draining: None,
            activation: None,
            source: None,
        }
    }
}

/// How serving an open camera ended.
pub(crate) enum Served {
    /// Asked to close, every sender gone, or a panic: the close sequence
    /// runs.
    Closed,
    /// A reopen's drain did not end: everything is leaked, nothing shut
    /// down.
    Leaked,
}

/// How one pass of a reopen ended.
enum Pass {
    Declined,
    Acted,
    Leaked,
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
    let mut parts = Parts::new(Arc::clone(&job.shared));
    // A panic while opening becomes `Other` and still runs the close
    // sequence, so no reader outlives `MFShutdown`.
    let built = catch_unwind(AssertUnwindSafe(|| open_first(&mut job, &mut parts)))
        .unwrap_or_else(|_| Err(other()));
    let served = match built {
        Ok(configured) => {
            let _ = job.answer.send(Ok(configured));
            serve_until_closed(&mut job, &mut parts)
        }
        Err(error) => {
            // Closed before the answer, so the guard is free when it comes.
            close(
                parts,
                started,
                job.guard.take(),
                job.seams.flush_bound,
                &job.trace,
            );
            let _ = job.answer.send(Err(error));
            let _ = job.closed.try_send(());
            return;
        }
    };
    // On every way serving ends, so a request left set reads as nothing
    // under way.
    job.reopen.end();
    match served {
        Served::Closed => {
            let bound = job.seams.flush_bound;
            close(parts, started, job.guard.take(), bound, &job.trace);
        }
        Served::Leaked => std::mem::forget((started, job.guard.take())),
    }
    let _ = job.closed.try_send(());
}

/// Opens `job.id`: the device of that exact link, never another.
fn open_first(job: &mut Job, parts: &mut Parts) -> Result<Configured, StageError> {
    let listed = (job.seams.listing)(job.ready)?;
    let found = choose(listed, &job.id, None).ok_or(capture(CaptureErrorKind::NotFound))?;
    build_new_session(job, parts, found)
}

/// Serves listing checks and reopens until asked to close or every sender
/// is gone. A panic here is caught, so the close sequence still runs after
/// it.
pub(crate) fn serve_until_closed(job: &mut Job, parts: &mut Parts) -> Served {
    match catch_unwind(AssertUnwindSafe(|| wait_for_close(job, parts))) {
        Ok(served) => served,
        Err(_) => {
            tracing::warn!("panic while serving the camera; closing it");
            Served::Closed
        }
    }
}

fn wait_for_close(job: &mut Job, parts: &mut Parts) -> Served {
    while !job.close_asked.load(SeqCst) {
        match job.inbox.recv() {
            Ok(Command::CheckListed) => check_listed(job),
            Ok(Command::Reopen) => {}
            Ok(Command::Close) | Err(_) => break,
        }
        // After every command: a full channel can hold back a request's
        // wake.
        if job.reopen.requested() && run_reopen(job, parts) {
            return Served::Leaked;
        }
    }
    Served::Closed
}

/// Stores whether the device open now is still listed. A listing that
/// failed stores nothing: could not be listed is not "not listed".
fn check_listed(job: &Job) {
    job.trace.note(Step::CheckListed);
    if let Ok(listed) = (job.seams.listing)(job.ready) {
        job.listed
            .store(choose(listed, &job.id, None).is_some(), SeqCst);
    }
}

/// Builds a session for `found` and makes its first request. A camera
/// with no mode cropping to the output takes two builds: the first answers
/// `NeedsScaling` with nothing left open, the device is looked up again by
/// the same link (never another: `choose` with no cause), and the second
/// build makes its reader with the video processor. A reader's attributes
/// are fixed when it is created, so a second activation is the way to
/// change them, as OpenCV's MSMF backend re-opens the device to change its
/// reader's attributes (`modules/videoio/src/cap_msmf.cpp`). Both builds
/// run inside the open's bound. The session count does not advance between
/// them.
fn build_new_session(
    job: &mut Job,
    parts: &mut Parts,
    found: Listed,
) -> Result<Configured, StageError> {
    let link = found.device.id.0.clone();
    let mode = match build_once(job, parts, found, None)? {
        Built::Ready(configured) => return finish(job, parts, configured),
        Built::NeedsScaling(mode) => mode,
    };
    // No request was ever made of the first build's reader (it never went
    // into the slot, and the builder released it); its session is stopped
    // all the same, and its source and activation shut down here, so the
    // second build's do not replace them unreleased.
    if let Some(session) = &parts.session {
        session.stop();
    }
    release_parts(parts, &job.trace);
    if job.close_asked.load(SeqCst) {
        return Err(other());
    }
    job.trace.note(Step::LookUp);
    let listed = (job.seams.listing)(job.ready)?;
    let Some(found) = choose(listed, &link, None) else {
        job.listed.store(false, SeqCst);
        return Err(capture(CaptureErrorKind::NotFound));
    };
    match build_once(job, parts, found, Some(mode))? {
        Built::Ready(configured) => finish(job, parts, configured),
        Built::NeedsScaling(_) => Err(not_offered()),
    }
}

/// One build for `found`, with fresh cells and a callback numbered by the
/// owner: each build gets a `Session` of its own (`callback.rs`), with the
/// current number.
fn build_once(
    job: &mut Job,
    parts: &mut Parts,
    found: Listed,
    scaled: Option<ScaledMode>,
) -> Result<Built, StageError> {
    let shared = Arc::clone(&job.shared);
    let number = shared.current_session();
    let session = Arc::new(Session::new(number));
    parts.session = Some(Arc::clone(&session));
    let callback = Callback { shared, session };
    let fresh = Fresh {
        ready: job.ready,
        found,
        callback,
        session: number,
        request: &job.request,
        closed: &job.close_asked,
        scaled,
    };
    (job.seams.build)(parts, fresh)
}

/// Makes the first request of the session the last build made. The drop's
/// flag is read again before that request: no sample is requested after
/// the drop.
fn finish(job: &Job, parts: &Parts, configured: Configured) -> Result<Configured, StageError> {
    // Redundant with `request_next`, which also reads the drop's flag and
    // refuses; kept so the owner says so itself. No test can tell the two
    // apart.
    if job.close_asked.load(SeqCst) {
        return Err(other());
    }
    let session = parts.session.as_ref().ok_or_else(other)?;
    // The layout before the first request; the diagnostics follow it.
    job.shared.set_configured(configured);
    if !job.shared.request_next(session) {
        return Err(other());
    }
    Ok(configured)
}

/// The product's session builder: activate, create the asynchronous reader
/// with converters on (ADR-0016's amendment), configure it, put it in the
/// slot beside the session's number. The drop's flag is read before the
/// activation, right after it (an activation that returned after the drop
/// makes nothing more) and before the reader goes into the slot. The tests
/// replace this builder, so its second and third reads of the flag have no
/// automated test; a device held in activation past the drop is a check by
/// hand. With `scaled`, the reader is made with the video processor. On
/// `NeedsScaling` the reader is released here and the source and the
/// activation are left in the parts for the owner to shut down
/// (`build_new_session`).
fn build_session(parts: &mut Parts, fresh: Fresh<'_>) -> Result<Built, StageError> {
    let Fresh {
        ready,
        found,
        callback,
        session,
        request,
        closed,
        scaled,
    } = fresh;
    let activation = found.activation.ok_or_else(other)?;
    parts.activation = Some(activation.clone());
    if closed.load(SeqCst) {
        return Err(other());
    }
    // SAFETY: a live activation object of a video capture device.
    let source: IMFMediaSource =
        unsafe { activation.ActivateObject() }.map_err(|error| activation_error(&error))?;
    parts.source = Some(source.clone());
    if closed.load(SeqCst) {
        return Err(other());
    }
    let callback: IMFSourceReaderCallback = callback.into();
    let attributes = reader_attributes(ready, &callback, scaled.is_some())?;
    // SAFETY: a live source and attribute store.
    let reader = unsafe { MFCreateSourceReaderFromMediaSource(&source, &attributes) }
        .map_err(|_| other())?;
    let configured = match configure(ready, &reader, request, scaled)? {
        Built::Ready(configured) => configured,
        Built::NeedsScaling(mode) => {
            // Released before the owner shuts the source down: releasing a
            // reader shuts its source down itself (Microsoft Learn,
            // `MFCreateSourceReaderFromMediaSource`), and the explicit
            // shut-down after it is what `formats_with` does too.
            drop(reader);
            return Ok(Built::NeedsScaling(mode));
        }
    };
    if closed.load(SeqCst) {
        return Err(other());
    }
    parts
        .shared
        .put_reader(session, Requester::Reader(Reader(reader)));
    Ok(Built::Ready(configured))
}

// --- the reopen run (`reopen.rs` for the order and its precedents) ---------------

/// Runs the requested reopen: one pass for the strongest cause asked, and
/// one more only for a stronger cause asked during a pass that did nothing.
/// Requests made during a pass that acted join it. Whether a drain leaked,
/// after which the owner serves nothing more and the request is left for
/// `Reopen::end` to answer.
fn run_reopen(job: &mut Job, parts: &mut Parts) -> bool {
    let mut ran = 0;
    loop {
        let asked = job.reopen.asked();
        let Some(cause) = cause_of(asked).filter(|_| asked > ran) else {
            if job.reopen.end_run_unless_stronger(ran) {
                return false;
            }
            continue;
        };
        ran = asked;
        match reopen_once(job, parts, cause) {
            Pass::Declined => {}
            Pass::Acted => {
                job.reopen.end_run();
                return false;
            }
            Pass::Leaked => return true,
        }
    }
}

/// One pass for `cause`: nothing once the drop has begun, else the rule
/// decides.
fn reopen_once(job: &mut Job, parts: &mut Parts, cause: ReopenCause) -> Pass {
    job.trace.note(Step::Reopen);
    if job.close_asked.load(SeqCst) {
        return Pass::Declined;
    }
    let delivering = job.reopen.counts.delivering();
    // Only the acted half: this run is itself the request.
    let warming = job.reopen.acted_unanswered(capture_now());
    let gone = !job.listed.load(SeqCst);
    if !reopen_acts(delivering, gone, warming) {
        tracing::debug!(?cause, delivering, warming, "reopen not needed");
        return Pass::Declined;
    }
    act(job, parts, cause)
}

/// The reopen itself, in `reopen.rs`'s order. After a rebuild that failed
/// at the listing, the look-up or the builder, the receivers get its error
/// once and then their own timeouts: the lost word holds nothing for the
/// new session. After a refused first request they get `Other` and keep
/// getting it: `request_next` lost `Other` for the new, current session,
/// which the timeout hook reports, and that one error is all the receivers
/// get. A first request refused because the drop's flag was seen loses
/// nothing (`request_next` returns before it asks), so `act` fails the
/// receivers once with the build's error; the close takes the publisher
/// anyway.
fn act(job: &mut Job, parts: &mut Parts, cause: ReopenCause) -> Pass {
    if !stop_session(parts, job.seams.flush_bound, &job.trace) {
        tracing::warn!("the camera did not drain for a reopen; its objects are leaked");
        // Every receiver returns `capture(Other)` for good, as after a
        // close, so the standing error cannot drift to a timeout.
        drop(job.shared.take_publisher());
        job.trace.note(Step::TakePublisher);
        leak(parts, &job.trace);
        return Pass::Leaked;
    }
    job.trace.note(Step::Drained);
    release_parts(parts, &job.trace);
    let baseline = job.shared.advance(&job.reopen.counts);
    job.trace.note(Step::Reset);
    if job.close_asked.load(SeqCst) {
        return Pass::Acted;
    }
    match rebuild(job, parts, cause) {
        Ok(()) => {
            // After the first request, the start of the warm-up; before the
            // run clears the request, so the fact never reads neither.
            job.reopen.note_acted(baseline, capture_now());
            tracing::info!(?cause, "camera reopened");
        }
        Err(error) => {
            release_built(parts, &job.trace);
            // One error reaches the receivers, not two: a refused first
            // request has failed them already.
            if job.shared.lost_kind().is_none() {
                job.shared.fail(error);
            }
            tracing::info!(?cause, error = ?error.stage, "camera reopen failed");
        }
    }
    Pass::Acted
}

/// Looks the device up and builds it, choosing with the stronger of the
/// pass's `cause` and the cause merged since (under
/// `WhenGone::OpenDefault`, a user's request that joined a device's pass
/// keeps its fallback; under `WhenGone::NotFound` there is none,
/// `choosing_cause`). A listing that failed
/// leaves `listed` as it is; a look-up that listed and found nothing
/// stores `listed = false`; a build that succeeded stores the link it
/// opened and `listed = true`.
fn rebuild(job: &mut Job, parts: &mut Parts, cause: ReopenCause) -> Result<(), StageError> {
    job.trace.note(Step::LookUp);
    let listed = (job.seams.listing)(job.ready)?;
    // Read once the listing has answered, so a request merged while it ran
    // counts.
    let merged = job.reopen.asked().max(rank(cause));
    let strongest = cause_of(merged).unwrap_or(cause);
    let choosing = choosing_cause(job.request.when_gone, strongest);
    let Some(found) = choose(listed, &job.id, choosing) else {
        job.listed.store(false, SeqCst);
        return Err(capture(CaptureErrorKind::NotFound));
    };
    let id = found.device.id.0.clone();
    build_new_session(job, parts, found)?;
    job.id = id;
    job.listed.store(true, SeqCst);
    Ok(())
}

/// Stops the session (first, so its cancelled reads post no error), takes
/// its reader into `parts.draining` and drains it; whether the drain held.
/// True when there was no reader to drain.
fn stop_session(parts: &mut Parts, bound: Duration, trace: &Trace) -> bool {
    if let Some(session) = &parts.session {
        session.stop();
    }
    parts.draining = parts.shared.take_reader();
    trace.note(Step::TakeReader);
    match (&parts.session, &parts.draining) {
        (Some(session), Some(reader)) => drain(session, reader, bound, trace),
        (_, draining) => draining.is_none(),
    }
}

/// `Flush` "discards all queued samples and cancels all pending sample
/// requests" (Microsoft Learn, `IMFSourceReader::Flush`); the drain holds
/// once its `OnFlush` came and none of the session's callbacks runs. A
/// refused `Flush` (an unplugged camera, after `lose`) never holds while a
/// read is outstanding; with none, it holds once no callback runs, waited
/// for within the same bound, so a callback just finishing (an unplug's
/// error inside `lose`) does not leak the camera. With neither a read nor a
/// callback, nothing can still use the reader.
fn drain(session: &Session, reader: &Requester, bound: Duration, trace: &Trace) -> bool {
    trace.note(Step::Flush);
    match reader.flush() {
        Ok(()) => session.wait_drained(bound),
        Err(_) => {
            if session.pending() {
                return false;
            }
            trace.note(Step::Idle);
            session.wait_idle(bound)
        }
    }
}

/// Releases the drained reader, then shuts the source and the activation
/// down, each once.
fn release_parts(parts: &mut Parts, trace: &Trace) {
    if let Some(reader) = parts.draining.take() {
        drop(reader);
        trace.note(Step::ReleaseReader);
    }
    if let Some(source) = parts.source.take() {
        // SAFETY: a live source, shut down once, its reader released.
        let _ = unsafe { source.Shutdown() };
        trace.note(Step::ShutDownSource);
    }
    if let Some(activation) = parts.activation.take() {
        // SAFETY: the live activation object that made the source.
        let _ = unsafe { activation.ShutdownObject() };
        trace.note(Step::ShutDownActivation);
    }
}

/// Leaks the reader, the source and the activation: nothing is shut down
/// under a reader that may still call back.
fn leak(parts: &mut Parts, trace: &Trace) {
    trace.note(Step::Leak);
    std::mem::forget((
        parts.draining.take(),
        parts.source.take(),
        parts.activation.take(),
    ));
}

/// Releases what a rebuild that failed after the look-up built. No request
/// is outstanding on any such path (a refused request clears `pending`),
/// so the reader is released without a flush, as close's rule allows.
fn release_built(parts: &mut Parts, trace: &Trace) {
    if let Some(session) = &parts.session {
        session.stop();
    }
    parts.draining = parts.shared.take_reader();
    trace.note(Step::TakeReader);
    release_parts(parts, trace);
}

/// The close sequence: the publisher, then the session's reader stopped,
/// taken and drained, then release and shut-down. The reader is taken out
/// of its slot before `Flush`, under the lock every request is made under,
/// so no request follows the flush. Leaks the reader, the source, the
/// activation object, Media Foundation, the apartment and the guard when
/// the drain does not hold within `bound`, and at once when a reopen's
/// drain was cut short by a panic (a reader in `draining`: whether its
/// flush is still in flight is unknown).
pub(crate) fn close(
    mut parts: Parts,
    started: Started,
    guard: Option<OpenGuard>,
    bound: Duration,
    trace: &Trace,
) {
    // Measuring build only: `GARIM_MEASURE_CLOSE` imitates a camera driver
    // whose close is slow (`slow-5s`), whose flush never completes
    // (`drain-never`) or whose source never answers `Shutdown`
    // (`shutdown-hang`). Any other value, or none, closes as the product does.
    let measure = std::env::var_os("GARIM_MEASURE_CLOSE");
    let measure = measure.as_deref().and_then(std::ffi::OsStr::to_str);
    if measure == Some("slow-5s") {
        tracing::warn!("measure: close slow-5s");
        std::thread::sleep(Duration::from_secs(5));
    }
    drop(parts.shared.take_publisher());
    trace.note(Step::TakePublisher);
    let mut drained = parts.draining.is_none() && stop_session(&mut parts, bound, trace);
    if drained && measure == Some("drain-never") {
        // The flush did complete; the wait is spent as if it had not, and
        // the objects are forgotten below exactly as for a real driver.
        tracing::warn!("measure: close drain-never");
        std::thread::sleep(bound);
        drained = false;
    }
    if drained && measure == Some("shutdown-hang") {
        // The drained reader is kept, not released: releasing a reader shuts
        // its source down itself (see `build_session`), and the device must
        // stay open. Nothing is shut down and this thread never returns.
        tracing::warn!("measure: close shutdown-hang");
        loop {
            std::thread::park();
        }
    }
    if !drained {
        tracing::warn!("the camera did not flush in time; its objects are leaked, not shut down");
        leak(&mut parts, trace);
        std::mem::forget((started, guard));
        return;
    }
    release_parts(&mut parts, trace);
    drop(started);
    drop(guard);
    trace.note(Step::ReleaseGuard);
}
