// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS capture backend on AVFoundation (ADR-0013). The host bundle
//! that carries it needs macOS 14 (`platform/macos/README.md`, issue #294);
//! the backend itself uses nothing newer than macOS 12.0 unguarded, by a
//! scan of the symbols it uses that no compiler has checked (ADR-0013).
//!
//! `open` chooses size, pixel format and rate from one device format, asks
//! the system for the device's own YUV code (`420v` for Motion-JPEG, which
//! the system then decodes), and converts each buffer once, on the private
//! serial capture queue, into the pool. Errors after open arrive through
//! notifications and the receivers' timeout hook and reach every receiver,
//! except that a camera opened in a capture child ([`ChildAvFoundation`])
//! reports an interruption and its end to the host instead.
//! `AvFoundation::reopener` stops and starts the session again inside
//! the same hand-off, on the camera's own serial queue (`reopen`).
//! `AvFoundation::on_arrival` reports cameras that arrive (`arrival`).
//! [`MacCapture`], the product's capture, opens each camera in a capture
//! process (ADR-0032) and lists through `AvFoundation`.
//!
//! The device stays locked for configuration from before `activeFormat` is
//! set until the camera is closed. A session with no preset that can be
//! set applies its default preset at `startRunning` and changes an unlocked
//! device's format (an external webcam asked for 1280x720 ran 1920x1080,
//! which no crop fits, so every buffer was refused); `InputPriority`, the
//! preset that would leave the format alone, does not exist on macOS
//! (`AVCaptureSessionPreset.h`). The cost, in Apple's words
//! (`AVCaptureDevice.h`, `lockForConfiguration:`): "Clients should only
//! hold the device lock if they require settable device properties to
//! remain unchanged. Holding the device lock unnecessarily may degrade
//! capture quality in other applications sharing the device." OBS does the
//! same (`plugins/mac-avcapture/OBSAVCapture.m` at obs-studio commit
//! 6b658101861d406e6e5c0e2d3c99fa094a0bfde4: `configureSession` locks at
//! `:522`, sets `activeFormat` and both frame durations to one `time` at
//! `:556-558`, and commits at `:560` without unlocking; the caller starts
//! the session at `:91-95`; it unlocks only on a device switch (`:201`) or
//! a return to a preset (`:391`)). OBS's `time` is the user's chosen rate
//! (`:418`, `:440`) or, when no range holds it, a range's own end duration
//! (`:500-510`, `fallbackFrameRateForFormat`); Garim asks for a whole rate
//! instead, so [`choose::frame_duration`] picks a range's own end duration
//! wherever the request is at or past that end. Fixing the rate also means
//! the camera cannot lower it in low light. Once running, the open checks
//! the device's active format and fails with `FormatNotOffered` if no crop
//! fits it: a camera whose frames would all be refused never counts as
//! open.
//!
//! Only when no listed mode crops to the output does the open take a mode
//! for the system to scale (`crate::choose::plan_format`, ADR-0017): the
//! output's video settings then ask for the output's width and height with
//! `AVVideoScalingModeResizeAspectFill`, and the system delivers buffers at
//! that size from the chosen mode, cropped to fill (measured on macOS
//! 26.6.2 in every code the backend reads). The size keys never go without
//! the mode key, because alone they are silently ignored whenever the size
//! would enlarge or change aspect ([`video_settings`]). The system would
//! deliver an odd size if asked, but only the output's size is asked for,
//! and the hand-off refuses an odd output before the device starts. The
//! open then checks that the device runs the chosen mode. Under scaling a
//! buffer keeps the output's size whatever the device does, so the
//! hand-off starts no new generation for a change on the device's side
//! (the device lock prevents one; a reopen starts a new generation through
//! its reset). A camera that ignored the request would have every buffer
//! refused by the hand-off (`FormatNotOffered` to every receiver, the
//! neutral frame, until the user acts), with one warning per change of the
//! buffers' size and again after each start; no such camera has been seen. A buffer of another size
//! that still crops would be cropped, warned about, and start a generation
//! as any change of size does.
//!
//! Invariants: `unsafe` stays in this module; no AVFoundation call is made
//! while the publisher's lock is held; no camera buffer, plane or pixel
//! leaves the capture queue or is logged; the frame path allocates nothing.

#![deny(clippy::undocumented_unsafe_blocks)]

mod access;
mod arrival;
mod backend;
mod capture;
mod choose;
mod delegate;
mod enter;
mod hardened;
#[cfg(feature = "helper")]
pub mod helper_roles;
mod mach;
mod peer;
mod pipe;
mod policy;
mod rendezvous;
mod reopen;
#[cfg(feature = "helper")]
mod responsible;
mod session;
mod spawn;
#[cfg(test)]
mod tests;

use std::num::NonZeroU32;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::Instant;

use block2::RcBlock;

use garim_core::{CaptureErrorKind, FrameSize, StageError};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, Bool};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureDevice, AVCaptureDeviceDiscoverySession, AVCaptureDeviceFormat,
    AVCaptureDeviceInput, AVCaptureDevicePosition, AVCaptureDeviceType,
    AVCaptureDeviceTypeBuiltInWideAngleCamera, AVCaptureSession, AVCaptureVideoDataOutput,
    AVMediaTypeVideo, AVVideoScalingModeKey, AVVideoScalingModeResizeAspectFill,
};
use objc2_core_media::{CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey, kCVPixelBufferWidthKey,
};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString};

use self::access::{OnAnswer, Waiters};
pub use self::capture::MacCapture;
use self::choose::{
    FrameDuration, Scaled, access_for_status, permission_for_status, plan_format, requested_code,
};
pub use self::delegate::capture_now;
use self::delegate::{Shared, StateReport};
pub(crate) use self::enter::enter_capture_process;
pub use self::hardened::process_is_hardened;
use self::reopen::{Found, Inner, State};
use self::session::{SessionParts, find_device, new_hand_off, observe, set_delegate};
use crate::capture::{
    Access, ActiveFormat, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, Diagnostics,
    Ending, Ends, Haste, OnArrival, RateRange, ReopenCause, Reopener,
};
use crate::ends::end_by_dropping_on_a_thread;
use crate::handoff::FrameReceiver;
use crate::open_guard::OpenGuard;
use crate::process::child::StateSink;
use objc2_core_foundation::{CFRunLoop, CFRunLoopRunResult, kCFRunLoopDefaultMode};

fn capture(kind: CaptureErrorKind) -> StageError {
    StageError::capture(kind)
}

/// The error of a failed step of an open: logs its codes as one warning,
/// numbers and the step's name only (a domain or a description could name
/// the device), and maps the code to its kind.
fn open_error(step: &'static str, error: &NSError) -> StageError {
    let (code, underlying) = session::codes_of(error);
    tracing::warn!(step, code, ?underlying, "camera open failed");
    capture(choose::kind_for_code(code))
}

/// The macOS camera system, through AVFoundation.
///
/// The host's main thread must run its run loop: AVFoundation's device
/// notifications are not documented to arrive without one. Correctness
/// does not depend on them, since the receivers' timeout check finds an
/// unplugged device on its own.
#[derive(Clone, Copy, Debug, Default)]
pub struct AvFoundation;

impl Capture for AvFoundation {
    type Camera = AvFoundationCamera;

    /// Built-in and external cameras, without Garim Camera. Reads no
    /// frame and asks no permission; never fails.
    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Ok(autoreleasepool(|_| list_devices()))
    }

    /// The system's preferred camera when this backend's listing contains
    /// it, else the first listed; never a camera the listing leaves out
    /// (maintainer, 2026-12-02: "the system's default camera where the
    /// system names one, else the first listed, never Garim Camera"). The
    /// system's choice is `systemPreferredCamera`, which weighs the user's
    /// preferred camera, "camera suspension" and Apple cameras that appear
    /// (`AVCaptureDevice.h`). Apple's Continuity Camera sample follows it
    /// (the article "Supporting Continuity Camera in your macOS app"), and
    /// so does FaceTime (WWDC22 session 10018). Chromium takes the
    /// listing's order without suspended cameras, reordered by its own
    /// stored ranking of the user's picks
    /// (`media/capture/video/apple/video_capture_device_factory_apple.mm`
    /// and `chrome/browser/media/prefs/capture_device_ranking.h` at chromium
    /// 4fd1c12); Firefox
    /// (`dom/media/systemservices/objc_video_capture/device_info_avfoundation.mm`
    /// at mozilla-firefox/firefox 5704be9) enumerates in the listing's
    /// order; the user's final choice is made in its permission prompt.
    /// FFmpeg (`libavdevice/avfoundation.m` at FFmpeg 34ea6f7) and GStreamer
    /// (`subprojects/gst-plugins-bad/sys/applemedia/avfvideosrc.m` at
    /// GStreamer/gstreamer 05b3780) take `defaultDeviceWithMediaType:`,
    /// whose header text names the built-in camera and says nothing of
    /// suspension or of the user's preference; OBS
    /// (`plugins/mac-avcapture/plugin-main.m` at obs-studio 6b65810) opens
    /// none until the user picks.
    ///
    /// The header asks adopters to "always key-value observe this property
    /// and update their AVCaptureSession’s input device", as Apple's
    /// sample, FaceTime and WebKit do. Garim departs from that: it reads
    /// the property once per call and does not follow it, because
    /// switching a running camera would be a reopen with neutral frames and
    /// another camera opened without the user asking; following it is left
    /// to a later design.
    ///
    /// Normally read after access is granted (a start asks first); what it
    /// returns otherwise is not documented. A command-line process outside
    /// an app bundle, with access granted, read nil with cameras listed
    /// (2026-12-02), where the header says only "If no camera is available
    /// nil is returned"; such a process opens the first listed, as it does for a
    /// camera named outside the listing. Read off the main thread, where
    /// `find_device` and the listing run, as WebKit does on its serial work
    /// queue (`Source/WebCore/platform/mediastream/mac/AVCaptureDeviceManager.mm`
    /// at apple-oss-distributions/WebKit 2331c43); a slow read delays a
    /// start, a reopen or a close waiting on it, never a frame. macOS before
    /// 13 has no such property; there, the first listed. Never fails.
    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        Ok(autoreleasepool(|_| {
            let preferred = if objc2::available!(macos = 13.0) {
                // SAFETY: a class property getter, present from macOS 13,
                // which the check above ensures; the device is retained.
                unsafe { AVCaptureDevice::systemPreferredCamera() }
            } else {
                None
            };
            // SAFETY: a property getter on a live device.
            let preferred = preferred.map(|device| unsafe { device.uniqueID() }.to_string());
            let chosen = choose::default_of(list_devices(), preferred.as_deref());
            let branch = match &preferred {
                None => "none",
                Some(id) if chosen.as_ref().is_some_and(|DeviceId(c)| c == id) => "listed",
                Some(_) => "not listed",
            };
            tracing::debug!(preferred = branch, "default camera chosen");
            chosen
        }))
    }

    /// Every format the device lists, its code as the device states it
    /// (`dmb1` included). Configures nothing. `NotFound` for an unknown id
    /// or Garim Camera.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        autoreleasepool(|_| {
            let found = find_device(&device.0).ok_or(capture(CaptureErrorKind::NotFound))?;
            Ok(formats_of(&found)
                .into_iter()
                .map(|(_, format)| format)
                .collect())
        })
    }

    /// Opens `device`. Fails, before anything is started, with `Busy` while
    /// another camera of this process is open or AVFoundation refuses the
    /// input; `NotFound` for an unknown id or Garim Camera (checked before
    /// permission); `Permission` unless access is granted (the status is
    /// read, never requested: [`Capture::request_access`] asks);
    /// `FormatNotOffered` when no format crops to the output size,
    /// or when the started camera runs in a format that does not (the
    /// session is then torn down);
    /// `Other` for an exception or a session that does not start.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(AvFoundationCamera, Vec<FrameReceiver>), StageError> {
        autoreleasepool(|_| open(device, request, None))
    }

    /// The video authorisation status: authorized is `Granted`, not
    /// determined `Pending`, anything else (or no media type) `Refused`.
    /// Never prompts. May be called repeatedly, also from a thread that has
    /// no autorelease pool of its own: the read drains its own.
    fn access_status(&self) -> Access {
        read_access()
    }

    /// When undecided, `on_answer` joins the process's one request,
    /// started here if none is in flight; every waiter of it gets the
    /// system's answer on an arbitrary queue.
    fn request_access(&self, on_answer: OnAnswer) -> Access {
        let (access, start) = WAITERS.join(read_access, on_answer);
        if start {
            start_request();
        }
        access
    }

    /// A handle that reopens `camera` on its private serial queue
    /// (`reopen`'s module doc has the order of the steps and what the
    /// receivers see). Requests made while a run is queued or running join
    /// it, with the strongest cause; only a stronger cause asked during a
    /// pass that did nothing gets one more pass. A run acts only while no
    /// frame has been handed over since the last error (a refused picture
    /// included), timeout or reopen; a device or permission cause also
    /// waits out an interruption of the session (AVFoundation restarts it
    /// itself) unless the device is known to be gone. It reopens the
    /// device with the session's unique id; when that is gone, a request
    /// of the user's opens the camera a fresh start would
    /// ([`Capture::default_device`]) if the camera was opened with
    /// `WhenGone::OpenDefault`; opened with `WhenGone::NotFound` it opens
    /// no other camera; a device's or a permission's request leaves
    /// `NotFound` standing. A USB camera's id can contain its port (see
    /// `find_camera`), so under `WhenGone::NotFound` the same camera
    /// plugged into another port stays not found until it is chosen again.
    /// A frame the receiver took just before the reset can still be shown;
    /// it passes the cover policy as every frame does. A late
    /// notification of the old run on the reused session gives the neutral
    /// frame and a standing error. Its `reopening` is `true` while a
    /// request is queued or running, and after a reopen that started the
    /// device until a frame, an error the backend posts, or
    /// `reopen::WARM_UP` (4 s), the longest a starting session is left
    /// alone. A receiver's own silence check (`Timeout`, or `NotFound` for
    /// a device gone) does not end it, so a receiver can be handed such
    /// an error while it still reads `true`: for at most the 4 s once the
    /// reopen has acted, and while a request is queued or running (the
    /// lookup, `startRunning`) for as long as that takes. Always `Some`.
    fn reopener(&self, camera: &AvFoundationCamera) -> Option<Reopener> {
        Some(reopen::handle(&camera.inner))
    }

    /// Keeps `notify` for the process and, at the first call, adds one
    /// observer of `AVCaptureDeviceWasConnectedNotification` that is never
    /// removed (`arrival`). `notify` runs on the thread that posts the
    /// notification, for a device of the listing's types with video that
    /// is not Garim Camera. Cameras present at the call are not announced
    /// by anything here; whether the system announces them is not
    /// documented, and they are assumed not to be.
    fn on_arrival(&self, notify: OnArrival) {
        arrival::listen(notify);
    }
}

/// The camera system of a capture child (ADR-0032): [`AvFoundation`],
/// whose cameras report an interruption and its end to the host through
/// the child side's state sink instead of failing their receivers, which
/// would end the child.
pub(crate) struct ChildAvFoundation {
    report: StateReport,
}

impl ChildAvFoundation {
    /// The system whose cameras report to `states`.
    pub(crate) fn new(states: StateSink) -> ChildAvFoundation {
        ChildAvFoundation {
            report: Arc::new(move |what| states.report(what)),
        }
    }
}

/// `AvFoundation`'s, item by item: several of the trait's defaults differ
/// from `AvFoundation`'s, so nothing is left to a default by accident.
impl Capture for ChildAvFoundation {
    type Camera = AvFoundationCamera;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        AvFoundation.devices()
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        AvFoundation.formats(device)
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        AvFoundation.default_device()
    }

    /// [`AvFoundation::open`], with the camera's report to the host.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(AvFoundationCamera, Vec<FrameReceiver>), StageError> {
        let report = Some(Arc::clone(&self.report));
        autoreleasepool(|_| open(device, request, report))
    }

    fn access_status(&self) -> Access {
        AvFoundation.access_status()
    }

    fn request_access(&self, on_answer: OnAnswer) -> Access {
        AvFoundation.request_access(on_answer)
    }

    /// The trait's `None`, on purpose: a child never reopens its camera
    /// (the host's policy decides, ADR-0032), and `AvFoundation`'s handle
    /// would rebuild the session inside the child.
    fn reopener(&self, _camera: &AvFoundationCamera) -> Option<Reopener> {
        None
    }

    fn on_arrival(&self, notify: OnArrival) {
        AvFoundation.on_arrival(notify);
    }
}

/// The device types `list_devices` asks for, which an arrival must also
/// have (`arrival`): built-in wide-angle and external cameras.
fn listed_types() -> [&'static AVCaptureDeviceType; 2] {
    // `External` exists from macOS 14 only and would be linked strongly;
    // its "deprecated synonym" `ExternalUnknown` (`AVCaptureDevice.h`:
    // available from 10.15, deprecated in 14.0) names the same cameras
    // before macOS 14 and still works on it.
    #[expect(
        deprecated,
        reason = "the external-camera type that exists before macOS 14"
    )]
    // SAFETY: AVFoundation's constant strings.
    unsafe {
        [
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            objc2_av_foundation::AVCaptureDeviceTypeExternalUnknown,
        ]
    }
}

fn list_devices() -> Vec<Device> {
    let types = NSArray::from_slice(&listed_types());
    // SAFETY: class methods with live arguments; the media type constant is
    // AVFoundation's.
    let found = unsafe {
        AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
            &types,
            AVMediaTypeVideo,
            AVCaptureDevicePosition::Unspecified,
        )
        .devices()
    };
    choose::listed(found.iter().map(|device| {
        // SAFETY: property getters on a live device.
        let (id, name) = unsafe { (device.uniqueID(), device.localizedName()) };
        (id.to_string(), name.to_string())
    }))
}

/// `duration` as frames per second, 0 for an invalid or zero duration.
fn fps_of(duration: CMTime) -> f64 {
    if duration.value <= 0 || duration.timescale <= 0 {
        return 0.0;
    }
    f64::from(duration.timescale) / duration.value as f64
}

/// The device's formats with their description; a format whose size is
/// not a frame size is left out.
fn formats_of(device: &AVCaptureDevice) -> Vec<(Retained<AVCaptureDeviceFormat>, DeviceFormat)> {
    // SAFETY: a property getter on a live device.
    let formats = unsafe { device.formats() };
    formats
        .iter()
        .filter_map(|format| {
            let description = describe(&format)?;
            Some((format, description))
        })
        .collect()
}

fn describe(format: &AVCaptureDeviceFormat) -> Option<DeviceFormat> {
    // SAFETY: property getters on a live format; its description is a
    // video format description.
    let (description, ranges) = unsafe {
        (
            format.formatDescription(),
            format.videoSupportedFrameRateRanges(),
        )
    };
    // SAFETY: `description` is a live video format description.
    let dimensions = unsafe { CMVideoFormatDescriptionGetDimensions(&description) };
    let size = FrameSize::new(
        u32::try_from(dimensions.width).ok()?,
        u32::try_from(dimensions.height).ok()?,
    )
    .ok()?;
    // SAFETY: a getter on a live format description.
    let code = unsafe { description.media_sub_type() }.to_be_bytes();
    let rates = ranges
        .iter()
        // SAFETY: getters on a live frame-rate range.
        .map(|range| unsafe {
            RateRange {
                min_fps: range.minFrameRate(),
                max_fps: range.maxFrameRate(),
            }
        })
        .collect();
    Some(DeviceFormat { size, code, rates })
}

/// The process's one access request and its waiters.
static WAITERS: Waiters = Waiters::new();

/// The video authorisation status; `None` when AVFoundation's media type
/// constant is missing. Reads only: never prompts.
fn video_status() -> Option<AVAuthorizationStatus> {
    // SAFETY: AVFoundation's constant string.
    let video = unsafe { AVMediaTypeVideo }?;
    // SAFETY: a class method with a live media type.
    Some(unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) })
}

fn read_access() -> Access {
    // The keeper's thread has no pool of its own and may ask often.
    autoreleasepool(|_| video_status().map_or(Access::Refused, access_for_status))
}

/// Starts the system's request; its handler answers every waiter.
/// `Waiters::answer` stops a waiter's panic, and the rest of the handler
/// (a flag, a lock that recovers from poison, `mem::take`) does not panic,
/// so nothing unwinds into the system's queue.
fn start_request() {
    autoreleasepool(|_| {
        // SAFETY: AVFoundation's constant string.
        let Some(video) = (unsafe { AVMediaTypeVideo }) else {
            // Not reached: a request is started only after a `Pending` read,
            // which needed this constant, and the constant is fixed when
            // AVFoundation loads.
            return;
        };
        let handler = RcBlock::new(|granted: Bool| WAITERS.answer(granted.as_bool()));
        // SAFETY: a class method with a live media type. The block captures
        // nothing and reaches only the process-wide `WAITERS`, which is
        // `Sync`: the handler "is called on an arbitrary dispatch queue"
        // (`AVCaptureDevice.h`), at most at the same time as a `join` on the
        // keeper's thread, and the lock orders the two.
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &handler) };
    });
}

/// The product's lookup ([`reopen::Find`]): the device with `id`; when it
/// is gone and the user asked, the camera a fresh start would open
/// ([`Capture::default_device`]: the system's preferred camera when
/// listed, else the first listed). OBS reopens only the device whose
/// `uniqueID` it stored (`plugins/mac-avcapture/OBSAVCapture.m`
/// L1141-1183 at obs-studio 6b65810) and Apple says the id "persists on
/// one system across device connections and disconnections"
/// (`AVCaptureDevice.h`, `uniqueID`); but FFmpeg reads a USB camera's id
/// as containing its port (`libavdevice/avfoundation.m` L940 at FFmpeg
/// abbe8ec), so the same camera in another port has another id. No
/// precedent falls back to another camera; Garim does so only on the
/// user's request for a camera opened with `WhenGone::OpenDefault` (for
/// one opened with `WhenGone::NotFound` the reopen asks as a device's:
/// `reopen::find_cause`), and only to what a start would open anyway. Never
/// returns Garim Camera.
fn find_camera(id: &str, cause: ReopenCause) -> Result<Option<Found>, StageError> {
    let found = |id: String| find_device(&id).map(|device| Found { device, id });
    if let Some(same) = found(id.to_owned()) {
        return Ok(Some(same));
    }
    if cause != ReopenCause::User {
        return Ok(None);
    }
    Ok(AvFoundation
        .default_device()?
        .and_then(|DeviceId(id)| found(id)))
}

/// Opens `id` as [`AvFoundation::open`] documents; `report` is the
/// camera's report to a host (`Some` in a capture child, [`Shared::new`]).
fn open(
    id: &DeviceId,
    request: CaptureRequest,
    report: Option<StateReport>,
) -> Result<(AvFoundationCamera, Vec<FrameReceiver>), StageError> {
    let guard = OpenGuard::acquire()?;
    let device = find_device(&id.0).ok_or(capture(CaptureErrorKind::NotFound))?;
    check_permission()?;
    let (shared, receivers) =
        new_hand_off(request.output_size, request.consumers, find_camera, report)?;
    shared.begin_session(&id.0, Retained::as_ptr(&device).addr());
    // SAFETY: a plain constructor.
    let session = unsafe { AVCaptureSession::new() };
    // From here on, every exit, a panic included, drops `parts`, which
    // tears down whatever was started.
    let mut parts = SessionParts::new(session, Arc::clone(&shared), Some(guard));
    let (requested_code, active) = start_device(&mut parts, &device, request)?;
    let state = State {
        parts: Some(parts),
        device: Some(device),
        request,
        requested_code,
        active,
    };
    Ok((AvFoundationCamera::from_state(state, shared), receivers))
}

/// Access as the system states it now: read, never requested (a prompt
/// here would have no one to answer). `Permission` unless granted.
fn check_permission() -> Result<(), StageError> {
    permission_for_status(video_status().ok_or(capture(CaptureErrorKind::Other))?)
}

/// The variable that names the sizes to hide (development only; see the
/// feature's comment in `Cargo.toml`).
#[cfg(feature = "dev-hide-modes")]
const HIDE_SIZES_VARIABLE: &str = "GARIM_DEV_HIDE_CAMERA_SIZES";

/// `formats` without the sizes the development variable names. With the
/// variable absent or empty the list is returned as it came and nothing
/// is logged. A value that cannot be read fails the start with
/// `capture(Other)`.
#[cfg(feature = "dev-hide-modes")]
fn without_hidden_sizes(
    mut formats: Vec<(Retained<AVCaptureDeviceFormat>, DeviceFormat)>,
) -> Result<Vec<(Retained<AVCaptureDeviceFormat>, DeviceFormat)>, StageError> {
    let sizes =
        choose::parse_hidden_sizes(std::env::var(HIDE_SIZES_VARIABLE)).inspect_err(|_| {
            tracing::warn!(
                "the development switch that hides camera modes has a value that cannot be read"
            );
        })?;
    let hidden = choose::hide_sizes(&mut formats, &sizes);
    if !sizes.is_empty() {
        tracing::info!(
            hidden,
            left = formats.len(),
            "development switch: camera modes were hidden from the choice"
        );
    }
    Ok(formats)
}

/// Chooses the device's format for `request`, configures and starts the
/// session (the one start path of `open` and a reopen), then checks the
/// format the device runs. Returns the code asked of the system and the
/// active format. On an error the caller undoes what `parts` records.
fn start_device(
    parts: &mut SessionParts,
    device: &Retained<AVCaptureDevice>,
    request: CaptureRequest,
) -> Result<([u8; 4], ActiveFormat), StageError> {
    let formats = formats_of(device);
    #[cfg(feature = "dev-hide-modes")]
    let formats = without_hidden_sizes(formats)?;
    let described: Vec<DeviceFormat> = formats.iter().map(|(_, format)| format.clone()).collect();
    let (choice, scaling) = plan_format(&described, request.output_size, request.fps)?;
    let (format, chosen) = formats
        .get(choice.format)
        .ok_or(capture(CaptureErrorKind::Other))?;
    let scaled = choose::scaled(scaling, chosen.size, request.output_size);
    let shared = Arc::clone(&parts.shared);
    // Every start writes it, so a start that needs no scaling clears what
    // an earlier one asked.
    shared.set_asked_size(scaled);
    let rate = (choice.rate, request.fps);
    let requested = start(parts, device, (format, chosen.code), rate, scaled, &shared)?;
    let active = read_back(device);
    tracing::info!(
        chosen_size = ?chosen.size,
        chosen_code = ?chosen.code,
        scaled = scaled.is_some(),
        active_size = ?active.map(|active| active.size),
        active_code = ?active.map(|active| active.code),
        active_min_fps = ?active.map(|active| active.min_fps),
        active_max_fps = ?active.map(|active| active.max_fps),
        "camera started"
    );
    choose::check_active(
        active.map(|active| active.size),
        request.output_size,
        scaled,
    )?;
    let active = active.ok_or(capture(CaptureErrorKind::FormatNotOffered))?;
    Ok((requested, active))
}

/// Configures the session inside one exception catch, then installs the
/// observers before `startRunning` so that a start failure that is posted
/// reaches the receivers. `startRunning` runs with the configuration
/// committed and the device still locked, so the session's default preset
/// cannot replace the chosen format (module doc). `scaled` is what the
/// output is asked to deliver when the mode needs scaling. Returns the
/// code asked of the system.
fn start(
    parts: &mut SessionParts,
    device: &Retained<AVCaptureDevice>,
    format: (&AVCaptureDeviceFormat, [u8; 4]),
    rate: (usize, NonZeroU32),
    scaled: Option<Scaled>,
    shared: &Arc<Shared>,
) -> Result<[u8; 4], StageError> {
    let configured = objc2::exception::catch(AssertUnwindSafe(|| {
        configure(parts, device, format, rate, scaled, shared)
    }));
    let requested = configured.map_err(|_| {
        tracing::warn!("exception while configuring the camera");
        capture(CaptureErrorKind::Other)
    })??;
    let device_object: &AnyObject = device;
    parts.observers = observe(&parts.session, Some(device_object), shared);
    parts.running = true;
    let session = parts.session.clone();
    // SAFETY: the session is live, configured and not inside a
    // configuration; a throw is caught.
    let started = objc2::exception::catch(AssertUnwindSafe(|| unsafe {
        session.startRunning();
        session.isRunning()
    }));
    if !matches!(started, Ok(true)) {
        return Err(capture(CaptureErrorKind::Other));
    }
    Ok(requested)
}

/// The session's configuration; every step is recorded in `parts` right
/// after it succeeds. The device is left locked, recorded in
/// `parts.locked_device`, so that the tear-down unlocks it.
fn configure(
    parts: &mut SessionParts,
    device: &Retained<AVCaptureDevice>,
    (format, native): (&AVCaptureDeviceFormat, [u8; 4]),
    rate: (usize, NonZeroU32),
    scaled: Option<Scaled>,
    shared: &Arc<Shared>,
) -> Result<[u8; 4], StageError> {
    let session = parts.session.clone();
    // SAFETY: the session is live and not running.
    unsafe { session.beginConfiguration() };
    parts.configuring = true;
    add_input(parts, &session, device)?;
    let output = add_output(parts, &session, shared)?;
    // SAFETY: a method on a live device, inside the configuration.
    unsafe { device.lockForConfiguration() }.map_err(|error| open_error("lock", &error))?;
    parts.locked_device = Some(device.clone());
    set_format(device, format, rate)?;
    let requested = requested_code(native, &available_codes(&output));
    let settings = video_settings(requested, scaled)?;
    // SAFETY: a setter on a live output with a dictionary of NSString keys
    // and NSNumber or NSString values, as `AVVideoSettings.h` describes
    // for uncompressed video; a throw is caught by the exception catch
    // around this function (`start`).
    unsafe { output.setVideoSettings(Some(&settings)) };
    // SAFETY: the session is inside the configuration begun above.
    unsafe { session.commitConfiguration() };
    parts.configuring = false;
    Ok(requested)
}

fn add_input(
    parts: &mut SessionParts,
    session: &AVCaptureSession,
    device: &AVCaptureDevice,
) -> Result<(), StageError> {
    // SAFETY: a constructor taking a live device.
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(device) }
        .map_err(|error| open_error("input", &error))?;
    // SAFETY: methods on a live session inside a configuration.
    unsafe {
        if !session.canAddInput(&input) {
            return Err(capture(CaptureErrorKind::Busy));
        }
        session.addInput(&input);
    }
    parts.input = Some(input);
    Ok(())
}

/// The video data output with the delegate on a private serial queue (the
/// header requires a serial queue for frames in order). Late frames are
/// discarded, as Chromium sets explicitly.
fn add_output(
    parts: &mut SessionParts,
    session: &AVCaptureSession,
    shared: &Arc<Shared>,
) -> Result<Retained<AVCaptureVideoDataOutput>, StageError> {
    // SAFETY: a plain constructor.
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    // SAFETY: a setter on a live output.
    unsafe { output.setAlwaysDiscardsLateVideoFrames(true) };
    parts.delegate = Some(set_delegate(&output, shared));
    // SAFETY: methods on a live session inside a configuration.
    unsafe {
        if !session.canAddOutput(&output) {
            return Err(capture(CaptureErrorKind::Other));
        }
        session.addOutput(&output);
    }
    parts.output = Some(output.clone());
    Ok(output)
}

/// Sets the chosen format and fixes its rate: both the minimum and the
/// maximum frame duration get the one duration [`choose::frame_duration`]
/// picks, either an end of the chosen range taken as the range's own
/// `CMTime` or a whole rate strictly inside it, so the header's exact range
/// check accepts it. Without the maximum the device keeps the range's
/// lowest rate as its lower bound.
fn set_format(
    device: &AVCaptureDevice,
    format: &AVCaptureDeviceFormat,
    (rate, fps): (usize, NonZeroU32),
) -> Result<(), StageError> {
    // SAFETY: a getter on a live format.
    let range = unsafe { format.videoSupportedFrameRateRanges() }
        .iter()
        .nth(rate)
        .ok_or(capture(CaptureErrorKind::Other))?;
    // SAFETY: getters on a live frame-rate range.
    let rates = unsafe {
        RateRange {
            min_fps: range.minFrameRate(),
            max_fps: range.maxFrameRate(),
        }
    };
    let duration = match choose::frame_duration(rates, fps) {
        // SAFETY: getters on a live frame-rate range.
        FrameDuration::Fastest => unsafe { range.minFrameDuration() },
        // SAFETY: as above.
        FrameDuration::Slowest => unsafe { range.maxFrameDuration() },
        FrameDuration::Whole(fps) => {
            let timescale =
                i32::try_from(fps.get()).map_err(|_| capture(CaptureErrorKind::Other))?;
            // SAFETY: a plain constructor; a positive timescale makes a
            // valid time.
            unsafe { CMTime::new(1, timescale) }
        }
    };
    // SAFETY: setters on a device locked for configuration, with one of its
    // own formats and a duration its chosen range accepts.
    unsafe {
        device.setActiveFormat(format);
        device.setActiveVideoMinFrameDuration(duration);
        device.setActiveVideoMaxFrameDuration(duration);
    }
    Ok(())
}

fn available_codes(output: &AVCaptureVideoDataOutput) -> Vec<[u8; 4]> {
    // SAFETY: a getter on a live output.
    let codes = unsafe { output.availableVideoCVPixelFormatTypes() };
    codes
        .iter()
        .map(|code| code.unsignedIntValue().to_be_bytes())
        .collect()
}

/// The output's video settings: the pixel format `code`, and for a mode
/// that needs scaling also the size to deliver with the aspect-fill
/// scaling mode. The size keys never go without the mode key: alone they
/// are silently ignored whenever the size would enlarge or change aspect
/// (measured on macOS 26.6.2), while the settings read back still show
/// them. Fails with `capture(Other)` when AVFoundation lacks either of the
/// scaling mode's constants, before any key is placed.
fn video_settings(
    code: [u8; 4],
    scaled: Option<Scaled>,
) -> Result<Retained<NSDictionary<NSString, AnyObject>>, StageError> {
    // SAFETY: CoreVideo's constant string.
    let code_key: &NSString = unsafe { kCVPixelBufferPixelFormatTypeKey }.as_ref();
    let code = NSNumber::numberWithUnsignedInt(u32::from_be_bytes(code));
    let Some(scaled) = scaled else {
        return Ok(NSDictionary::from_slices(
            &[code_key],
            &[&*code as &AnyObject],
        ));
    };
    // SAFETY: AVFoundation's constant strings, set when it loads.
    let (mode_key, fill) = unsafe { (AVVideoScalingModeKey, AVVideoScalingModeResizeAspectFill) };
    let mode_key = mode_key.ok_or(capture(CaptureErrorKind::Other))?;
    let fill = fill.ok_or(capture(CaptureErrorKind::Other))?;
    // SAFETY: CoreVideo's constant strings.
    let (width_key, height_key) = unsafe { (kCVPixelBufferWidthKey, kCVPixelBufferHeightKey) };
    let width = NSNumber::numberWithUnsignedInt(scaled.deliver.width());
    let height = NSNumber::numberWithUnsignedInt(scaled.deliver.height());
    let keys: [&NSString; 4] = [code_key, width_key.as_ref(), height_key.as_ref(), mode_key];
    let values: [&AnyObject; 4] = [&code, &width, &height, fill];
    Ok(NSDictionary::from_slices(&keys, &values))
}

/// The device's active format and rate after start, for the open's check
/// and the diagnostics; `None` when the format's size cannot be read.
fn read_back(device: &AVCaptureDevice) -> Option<ActiveFormat> {
    // SAFETY: getters on a live, running device.
    let (format, fastest, slowest) = unsafe {
        (
            device.activeFormat(),
            device.activeVideoMinFrameDuration(),
            device.activeVideoMaxFrameDuration(),
        )
    };
    let described = describe(&format)?;
    Some(ActiveFormat {
        size: described.size,
        code: described.code,
        min_fps: fps_of(slowest),
        max_fps: fps_of(fastest),
    })
}

/// An open AVFoundation camera. Dropping it closes it as
/// [`Capture::Camera`] describes: it first makes every reopen handle do
/// nothing and waits for a reopen that is running (at most one
/// `stopRunning` and one `startRunning`), then tears down. When the drop
/// returns: the session has stopped (`stopRunning` is synchronous); the
/// observers are removed; the output's delegate is cleared and its
/// capture queue drained, so no frame callback is running or will run;
/// every receiver has been woken and is closed; the input and output are
/// removed; and another camera may be opened. A reopen that panicked does
/// not stop the drop. Must not be dropped on the camera's reopen queue,
/// which no caller can reach.
pub struct AvFoundationCamera {
    inner: Arc<Inner>,
}

impl AvFoundationCamera {
    fn from_state(state: State, shared: Arc<Shared>) -> AvFoundationCamera {
        AvFoundationCamera {
            inner: Inner::new(state, shared),
        }
    }
}

impl Drop for AvFoundationCamera {
    fn drop(&mut self) {
        self.inner.close();
    }
}

/// By dropping it on a thread of its own (`ends.rs`): the drop returns
/// only once the session has stopped and the one-camera guard is
/// released, and assumes no particular thread (only never the reopen
/// queue, which the helper's thread is not).
impl Ends for AvFoundationCamera {
    fn end(self: Box<Self>, _haste: Haste, now: Instant) -> Box<dyn Ending> {
        end_by_dropping_on_a_thread(*self, now)
    }
}

impl std::fmt::Debug for AvFoundationCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvFoundationCamera").finish_non_exhaustive()
    }
}

/// What `camera` has seen so far: always `Some` on macOS. Takes the
/// camera's state lock, so it waits while a reopen runs (it is a
/// diagnostics call, never per frame), and the publisher's lock briefly;
/// never fails. After a reopen, `active` and `requested_code` are the
/// reopened session's; after a failed one, the last started session's.
/// `flagged` and `undecoded` are always 0 here.
pub fn camera_diagnostics(camera: &AvFoundationCamera) -> Option<Diagnostics> {
    use std::sync::atomic::Ordering::Relaxed;
    let (active, requested_code) = {
        let state = camera.inner.lock();
        (state.active, state.requested_code)
    };
    let shared = &camera.inner.shared;
    Some(Diagnostics {
        active,
        requested_code,
        last_buffer_code: delegate::last_code(shared),
        last_matrix: delegate::last_matrix(shared),
        pool_drops: delegate::pool_drops(shared),
        late_drops: shared.late.load(Relaxed),
        unknown_code: shared.unknown_code.load(Relaxed),
        out_of_bounds: shared.out_of_bounds.load(Relaxed),
        flagged: 0,
        undecoded: 0,
    })
}

/// How long one slice of the main run loop lasts.
const RUN_LOOP_SLICE: std::time::Duration = std::time::Duration::from_millis(250);

/// Serves the calling thread's run loop, in its default mode, in slices of
/// at most 250 ms, until `done` returns `true` between two slices. Call it
/// on the main thread of a program that has no run loop of its own (a
/// command-line tool): AVFoundation's device notifications are not
/// documented to arrive without one. A slice with no source to serve
/// returns at once and sleeps out its time instead, so the thread never
/// spins. Never fails.
pub fn serve_main_thread_until(mut done: impl FnMut() -> bool) {
    // SAFETY: CoreFoundation's constant string, set when it loads.
    let mode = unsafe { kCFRunLoopDefaultMode };
    while !done() {
        let result = CFRunLoop::run_in_mode(mode, RUN_LOOP_SLICE.as_secs_f64(), false);
        if result == CFRunLoopRunResult::Finished {
            std::thread::sleep(RUN_LOOP_SLICE);
        }
    }
}
