// SPDX-License-Identifier: GPL-3.0-or-later
//! A scriptable [`Capture`] for tests, behind the `fake` feature, which only
//! `[dev-dependencies]` enable.
//!
//! [`FakeCamera`] drives the real publisher on the test's own thread, so the
//! script is the order of calls: a frame is [`FakeCamera::deliver`], an
//! error is [`FakeCamera::fail`], a timeout is no call at all, and a slow
//! consumer is a test that holds its handles. Time is the
//! [`CaptureTime`] the test passes; no clock is read. The fakes allocate
//! freely; they are never on the frame path of a shipped build.

use std::num::NonZeroU8;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use crate::capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, OnArrival, RateRange,
    ReopenCause, Reopener, WhenGone,
};
pub use crate::convert::Layout;
use crate::convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
use crate::handoff::{FrameReceiver, Publisher, hand_off};

/// The one device a [`FakeCapture`] lists.
const DEVICE: &str = "fake-camera";

/// A camera system with one device, `fake-camera`, which one camera at a
/// time may hold. Its cameras can be asked to reopen unless
/// [`FakeCapture::without_reopener`] said otherwise. A clone is the same
/// system: it shares the device, the access and the arrival callback.
#[derive(Clone, Debug, Default)]
pub struct FakeCapture {
    open_error: Option<StageError>,
    in_use: Arc<AtomicBool>,
    access: FakeAccess,
    no_reopener: bool,
    arrival: ArrivalSlot,
}

/// The callback [`Capture::on_arrival`] left, shared by every clone.
#[derive(Clone, Default)]
struct ArrivalSlot(Arc<Mutex<Option<Arrival>>>);

type Arrival = Arc<dyn Fn() + Send + Sync>;

/// Says whether a callback is kept, not what it is.
impl std::fmt::Debug for ArrivalSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kept = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_some();
        f.debug_tuple("ArrivalSlot").field(&kept).finish()
    }
}

/// The fake system's camera access, shared by every clone: what it says,
/// the `on_answer`s it keeps while `Pending`, and how often it was read
/// and asked. `Granted` until [`FakeAccess::set`].
#[derive(Clone, Default)]
pub struct FakeAccess(Arc<Mutex<AccessScript>>);

#[derive(Default)]
struct AccessScript {
    status: Option<Access>,
    answer_inside: Option<bool>,
    waiting: Vec<Box<dyn FnOnce(bool) + Send>>,
    requests: u64,
    status_reads: u64,
}

impl FakeAccess {
    fn lock(&self) -> MutexGuard<'_, AccessScript> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What the system says from now on.
    pub fn set(&self, access: Access) {
        self.lock().status = Some(access);
    }

    /// From now on a request that finds `Pending` calls its `on_answer`
    /// with `granted` before it returns `Pending`, as the trait allows,
    /// and the status becomes the answer.
    pub fn answer_inside_the_request(&self, granted: bool) {
        self.lock().answer_inside = Some(granted);
    }

    /// The user's answer: the status becomes `Granted` or `Refused`, and
    /// every kept `on_answer` is called once with `granted`, with no lock
    /// held. A second answer finds none kept.
    pub fn answer(&self, granted: bool) {
        let waiting = {
            let mut script = self.lock();
            script.status = Some(decided(granted));
            std::mem::take(&mut script.waiting)
        };
        for on_answer in waiting {
            on_answer(granted);
        }
    }

    /// Calls of `request_access` so far.
    pub fn requests(&self) -> u64 {
        self.lock().requests
    }

    /// Calls of `access_status` so far.
    pub fn status_reads(&self) -> u64 {
        self.lock().status_reads
    }

    fn status(&self) -> Access {
        let mut script = self.lock();
        script.status_reads += 1;
        script.status.unwrap_or(Access::Granted)
    }

    fn request(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        let mut script = self.lock();
        script.requests += 1;
        let status = script.status.unwrap_or(Access::Granted);
        if status != Access::Pending {
            return status;
        }
        match script.answer_inside {
            Some(granted) => {
                script.status = Some(decided(granted));
                drop(script);
                on_answer(granted);
            }
            None => script.waiting.push(on_answer),
        }
        Access::Pending
    }
}

fn decided(granted: bool) -> Access {
    if granted {
        Access::Granted
    } else {
        Access::Refused
    }
}

/// Prints the status and the counts, not the kept callbacks.
impl std::fmt::Debug for FakeAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let script = self.lock();
        f.debug_struct("FakeAccess")
            .field("status", &script.status)
            .field("waiting", &script.waiting.len())
            .field("requests", &script.requests)
            .finish_non_exhaustive()
    }
}

impl FakeCapture {
    /// This system's access, to script and to read its counts.
    pub fn access(&self) -> FakeAccess {
        self.access.clone()
    }

    /// A system whose device opens.
    pub fn new() -> FakeCapture {
        FakeCapture::default()
    }

    /// A system whose `open` always fails with `error`.
    pub fn failing_open(error: StageError) -> FakeCapture {
        FakeCapture {
            open_error: Some(error),
            ..FakeCapture::default()
        }
    }

    /// The same system, whose `reopener` answers `None`, as a backend that
    /// cannot reopen does.
    pub fn without_reopener(self) -> FakeCapture {
        FakeCapture {
            no_reopener: true,
            ..self
        }
    }

    /// A camera arrives: calls the callback [`Capture::on_arrival`] left,
    /// on this thread with no lock held; nothing when none was left. The
    /// fake lists the same one device before and after: a test that needs
    /// a device to appear scripts its own listing.
    pub fn arrive(&self) {
        let notify = self
            .arrival
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(notify) = notify {
            notify();
        }
    }

    /// The id of the one device.
    pub fn device() -> DeviceId {
        DeviceId(String::from(DEVICE))
    }

    fn check(&self, device: &DeviceId) -> Result<(), StageError> {
        if device.0 == DEVICE {
            Ok(())
        } else {
            Err(StageError::capture(CaptureErrorKind::NotFound))
        }
    }
}

impl Capture for FakeCapture {
    type Camera = FakeCamera;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        Ok(vec![Device {
            id: FakeCapture::device(),
            name: String::from("Fake camera"),
        }])
    }

    /// One format: 1280x720 `420v` at 30 fps.
    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        self.check(device)?;
        let size =
            FrameSize::new(1280, 720).map_err(|_| StageError::capture(CaptureErrorKind::Other))?;
        let rates = vec![RateRange {
            min_fps: 30.0,
            max_fps: 30.0,
        }];
        Ok(vec![DeviceFormat {
            size,
            code: *b"420v",
            rates,
        }])
    }

    /// Fails with the scripted error, `NotFound` for another id, `Busy`
    /// while another camera is open, and as the hand-off does.
    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(FakeCamera, Vec<FrameReceiver>), StageError> {
        if let Some(error) = self.open_error {
            return Err(error);
        }
        self.check(device)?;
        if self.in_use.swap(true, Ordering::SeqCst) {
            return Err(StageError::capture(CaptureErrorKind::Busy));
        }
        match hand_off(request.output_size, request.consumers, None) {
            Ok((publisher, receivers)) => {
                let in_use = Arc::clone(&self.in_use);
                let camera = FakeCamera {
                    publisher,
                    in_use,
                    reopens: Arc::default(),
                    reopening: Arc::default(),
                };
                Ok((camera, receivers))
            }
            Err(error) => {
                self.in_use.store(false, Ordering::SeqCst);
                Err(error)
            }
        }
    }

    /// The scripted status; counted.
    fn access_status(&self) -> Access {
        self.access.status()
    }

    /// The scripted status; counted. While `Pending`, `on_answer` is kept
    /// for [`FakeAccess::answer`], or called at once when the script says so.
    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        self.access.request(on_answer)
    }

    /// A handle that records each cause with `camera`, for
    /// [`FakeCamera::take_reopens`]; it reopens nothing; the test plays the
    /// backend. It opens no other camera under either
    /// [`WhenGone`] policy: it reopens nothing. It holds
    /// the record weakly, so it keeps nothing of the
    /// camera alive and a call after the camera dropped does nothing.
    /// The fake never has a reopen in flight, so it records every call.
    /// Its `reopening` says what [`FakeCamera::set_reopening`] last set,
    /// `false` before and once the camera dropped; no rule ties it to the
    /// requests.
    fn reopener(&self, camera: &FakeCamera) -> Option<Reopener> {
        if self.no_reopener {
            return None;
        }
        let reopens: Weak<Mutex<Vec<ReopenCause>>> = Arc::downgrade(&camera.reopens);
        let reopening = Arc::downgrade(&camera.reopening);
        Some(Reopener {
            ask: Box::new(move |cause| {
                if let Some(reopens) = reopens.upgrade() {
                    reopens
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .push(cause);
                }
            }),
            reopening: Arc::new(move || {
                reopening
                    .upgrade()
                    .is_some_and(|flag| flag.load(Ordering::SeqCst))
            }),
        })
    }

    /// Keeps `notify` for [`FakeCapture::arrive`], replacing an earlier
    /// one. Announces nothing at the call.
    fn on_arrival(&self, notify: OnArrival) {
        *self
            .arrival
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Arc::from(notify));
    }
}

/// An open fake camera. Dropping it closes it as the trait describes.
pub struct FakeCamera {
    publisher: Publisher,
    in_use: Arc<AtomicBool>,
    /// What the handles of [`FakeCapture::reopener`] asked, in order.
    reopens: Arc<Mutex<Vec<ReopenCause>>>,
    /// What the reopener's `reopening` says.
    reopening: Arc<AtomicBool>,
}

impl FakeCamera {
    /// Publishes `picture`, captured at `time`, as a backend's capture
    /// thread would, with the same failures.
    pub fn deliver(&mut self, picture: &SourcePicture<'_>, time: CaptureTime) {
        self.publisher.publish(picture, time);
    }

    /// Reports `error` to every receiver, as a backend does for a device
    /// error.
    pub fn fail(&mut self, error: StageError) {
        self.publisher.fail(error);
    }

    /// Pictures dropped because every pool slot was held.
    pub fn dropped_frames(&self) -> u64 {
        self.publisher.dropped_frames()
    }

    /// Sets what the reopener's `reopening` says from now on, as a
    /// backend's reopen would; the test plays the backend.
    pub fn set_reopening(&self, reopening: bool) {
        self.reopening.store(reopening, Ordering::SeqCst);
    }

    /// The reopens asked of this camera since the last call, in order.
    pub fn take_reopens(&mut self) -> Vec<ReopenCause> {
        std::mem::take(&mut *self.reopens.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Drop for FakeCamera {
    fn drop(&mut self) {
        self.in_use.store(false, Ordering::SeqCst);
    }
}

impl std::fmt::Debug for FakeCamera {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeCamera").finish_non_exhaustive()
    }
}

/// A camera picture with owned planes, tightly packed (each stride is one
/// row). Allocates; for tests only.
#[derive(Clone)]
pub struct FakePicture {
    layout: Layout,
    size: FrameSize,
    planes: [(Vec<u8>, usize); 2],
    /// The range [`FakePicture::picture`] reports; `Limited` unless set.
    pub range: ColourRange,
    /// The matrix [`FakePicture::picture`] reports; `None` unless set.
    pub matrix: Option<Matrix>,
}

/// Prints the description and the planes' lengths, never their bytes.
impl std::fmt::Debug for FakePicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakePicture")
            .field("picture", &self.picture())
            .finish()
    }
}

/// The YUV marker: dark, and neither neutral nor the fake cover's byte.
const MARKER_YUV: [u8; 3] = [0x28, 0x90, 0x70];
/// The BGRA marker pixel.
const MARKER_BGRA: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];

impl FakePicture {
    /// A picture whose byte at (`plane`, `row`, `column`) is
    /// `byte(plane, row, column)`, column counted in bytes. NV12 has the
    /// luma plane 0 (`width` bytes by `height` rows) and the U, V plane 1
    /// (`width` bytes by `height / 2` rows); UYVY and YUY2 have one plane of
    /// `2 * width` bytes a row, BGRA one of `4 * width`.
    pub fn from_fn(
        layout: Layout,
        size: FrameSize,
        byte: impl Fn(usize, usize, usize) -> u8,
    ) -> FakePicture {
        let (width, height) = (size.width() as usize, size.height() as usize);
        let shapes = match layout {
            Layout::Nv12 => [(width, height), (width, height / 2)],
            Layout::Uyvy | Layout::Yuy2 => [(2 * width, height), (0, 0)],
            Layout::Bgra => [(4 * width, height), (0, 0)],
        };
        let planes = [0, 1].map(|plane| {
            let (row, rows) = shapes[plane];
            let bytes = (0..rows * row)
                .map(|at| byte(plane, at / row.max(1), at % row.max(1)))
                .collect();
            (bytes, row)
        });
        FakePicture {
            layout,
            size,
            planes,
            range: ColourRange::Limited,
            matrix: None,
        }
    }

    /// Every pixel one marker colour: `[0x11, 0x22, 0x33, 0xFF]` for BGRA,
    /// and Y 0x28, U 0x90, V 0x70 for the YUV layouts. None of its bytes is
    /// the neutral 0x80 or the fake cover's 0x5A.
    pub fn marker(layout: Layout, size: FrameSize) -> FakePicture {
        let [y, u, v] = MARKER_YUV;
        FakePicture::from_fn(layout, size, move |plane, _, column| match layout {
            Layout::Nv12 if plane == 0 => y,
            Layout::Nv12 => [u, v][column % 2],
            Layout::Uyvy => [u, y, v, y][column % 4],
            Layout::Yuy2 => [y, u, y, v][column % 4],
            Layout::Bgra => MARKER_BGRA[column % 4],
        })
    }

    /// The same picture with `extra` bytes of padding after every row, and
    /// each plane cut to the shortest length a camera may hand over:
    /// `stride * (rows - 1) + row`, no padding after the last row.
    pub fn padded(&self, extra: usize) -> FakePicture {
        let mut picture = self.clone();
        for (bytes, stride) in &mut picture.planes {
            let row = *stride;
            if row == 0 {
                continue;
            }
            let mut padded = Vec::new();
            for line in bytes.chunks(row) {
                padded.extend_from_slice(line);
                padded.resize(padded.len() + extra, 0xA5);
            }
            padded.truncate(padded.len() - extra);
            *bytes = padded;
            *stride = row + extra;
        }
        picture
    }

    /// A BGRA marker picture whose last row is missing.
    pub fn short(size: FrameSize) -> FakePicture {
        let mut picture = FakePicture::marker(Layout::Bgra, size);
        let (bytes, stride) = &mut picture.planes[0];
        bytes.truncate(bytes.len() - *stride);
        picture
    }

    /// A BGRA picture with no bytes at all.
    pub fn empty(size: FrameSize) -> FakePicture {
        let mut picture = FakePicture::marker(Layout::Bgra, size);
        picture.planes[0].0.clear();
        picture
    }

    /// The picture as a backend would describe it.
    pub fn picture(&self) -> SourcePicture<'_> {
        let [(first, stride), (second, second_stride)] = &self.planes;
        let plane = Plane {
            bytes: first,
            stride: *stride,
        };
        let planes = match self.layout {
            Layout::Nv12 => SourcePlanes::Nv12 {
                y: plane,
                uv: Plane {
                    bytes: second,
                    stride: *second_stride,
                },
            },
            Layout::Uyvy => SourcePlanes::Uyvy(plane),
            Layout::Yuy2 => SourcePlanes::Yuy2(plane),
            Layout::Bgra => SourcePlanes::Bgra(plane),
        };
        SourcePicture {
            size: self.size,
            planes,
            range: self.range,
            matrix: self.matrix,
        }
    }
}

/// Opens [`FakeCapture::device`] of `capture` at `output_size` for
/// `consumers` consumers at 30 fps.
pub fn open_fake(
    capture: &FakeCapture,
    output_size: FrameSize,
    consumers: NonZeroU8,
) -> Result<(FakeCamera, Vec<FrameReceiver>), StageError> {
    let request = CaptureRequest {
        output_size,
        fps: std::num::NonZeroU32::MIN.saturating_add(29),
        consumers,
        when_gone: WhenGone::OpenDefault,
    };
    capture.open(&FakeCapture::device(), request)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_status_never_asks() {
        let capture = FakeCapture::new();
        let access = capture.access();
        access.set(Access::Pending);
        assert_eq!(capture.access_status(), Access::Pending);
        assert_eq!((access.requests(), access.status_reads()), (0, 1));
    }

    fn opened(capture: &FakeCapture) -> FakeCamera {
        let size = FrameSize::new(64, 64).unwrap();
        open_fake(capture, size, NonZeroU8::MIN).unwrap().0
    }

    #[test]
    fn a_reopen_request_reaches_the_camera_with_its_cause_in_order() {
        let capture = FakeCapture::new();
        let mut camera = opened(&capture);
        let reopen = capture.reopener(&camera).unwrap().ask;
        reopen(ReopenCause::Device);
        reopen(ReopenCause::User);
        reopen(ReopenCause::Permission);
        assert_eq!(
            camera.take_reopens(),
            [
                ReopenCause::Device,
                ReopenCause::User,
                ReopenCause::Permission
            ]
        );
        assert_eq!(camera.take_reopens(), []);
    }

    #[test]
    fn a_request_after_the_camera_dropped_goes_nowhere() {
        let capture = FakeCapture::new();
        let camera = opened(&capture);
        let reopen = capture.reopener(&camera).unwrap().ask;
        let list = Arc::downgrade(&camera.reopens);
        drop(camera);
        reopen(ReopenCause::User);
        assert!(
            list.upgrade().is_none(),
            "the handle kept the camera's state"
        );
    }

    #[test]
    fn the_reopening_fact_follows_the_switch() {
        let capture = FakeCapture::new();
        let camera = opened(&capture);
        let reopening = capture.reopener(&camera).unwrap().reopening;
        assert!(!reopening());
        camera.set_reopening(true);
        assert!(reopening());
        camera.set_reopening(false);
        assert!(!reopening());
        camera.set_reopening(true);
        drop(camera);
        assert!(!reopening(), "a closed camera is not reopening");
    }

    #[test]
    fn a_system_without_a_reopener_gives_none() {
        let capture = FakeCapture::new().without_reopener();
        assert!(capture.reopener(&opened(&capture)).is_none());
    }

    #[test]
    fn an_arrival_reaches_the_callback() {
        use std::sync::atomic::AtomicU64;

        let capture = FakeCapture::new();
        // Nothing registered: an arrival goes nowhere.
        capture.arrive();
        let calls = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&calls);
        capture.on_arrival(Box::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }));
        // A clone is the same system.
        capture.clone().arrive();
        capture.arrive();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_handle_is_send() {
        fn send<T: Send>() {}
        send::<crate::capture::Reopener>();
    }
}
