// SPDX-License-Identifier: GPL-3.0-or-later
//! The real loop source's test parts: a camera system that wraps the fake
//! capture, scripts its device list and its default camera, records each
//! request, counts lists, default lookups, opens and closes, forwards
//! camera access to the fake, and shares the open camera with the test, so
//! the test delivers frames to the loop the source started, and passes a
//! camera's arrival through to the fake. The virtual camera is
//! `garim-vcam`'s fake, made through `from_parts`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use garim_app::artwork::{self, BundledArtwork};
use garim_app::install::YUNET_SHA256;
use garim_app::keeper::{LoopSource, Started};
use garim_app::pipeline::{DetectorSource, Limits, Status};
use garim_app::settings::UserSettings;
use garim_app::source::Source;
use garim_capture::fake::{FakeCamera as CaptureCamera, FakeCapture, FakePicture, Layout};
use garim_capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, EndState, Ending, Ends,
    FrameReceiver, Haste, How, OnArrival, ReopenCause, Reopener, WhenGone, capture_now,
};
use garim_core::{FrameSize, StageError};
use garim_vcam::fake::FakeCamera as Transport;
use garim_vision::DetectionRule;

pub const GUARD: Duration = Duration::from_secs(5);

/// Limits for `Source::with_limits` under which no capture timeout and no
/// late pair can come within a test's guard, so a test that hands frames
/// one at a time never races the loop's own timers.
pub const UNHURRIED: Limits = Limits {
    capture_timeout: Duration::from_secs(30),
    output_limit: Duration::from_secs(60),
};

/// What the test reads of the camera system after a start.
#[derive(Clone, Default)]
pub struct Record {
    pub opens: Arc<AtomicU64>,
    /// Calls of `devices`, the one `default_device` makes when no default
    /// is scripted among them.
    pub lists: Arc<AtomicU64>,
    /// Calls of `default_device`, scripted or not.
    pub defaults: Arc<AtomicU64>,
    pub closes: Arc<AtomicU64>,
    pub requests: Arc<Mutex<Vec<(DeviceId, CaptureRequest)>>>,
    camera: Arc<Mutex<Option<CaptureCamera>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Record {
    pub fn opens(&self) -> u64 {
        self.opens.load(Ordering::SeqCst)
    }

    pub fn lists(&self) -> u64 {
        self.lists.load(Ordering::SeqCst)
    }

    pub fn defaults(&self) -> u64 {
        self.defaults.load(Ordering::SeqCst)
    }

    pub fn closes(&self) -> u64 {
        self.closes.load(Ordering::SeqCst)
    }

    /// Delivers `picture` now, on the capture clock the source's loop reads;
    /// `false` when no camera is open.
    pub fn deliver(&self, picture: &FakePicture) -> bool {
        let mut camera = lock(&self.camera);
        let Some(camera) = camera.as_mut() else {
            return false;
        };
        camera.deliver(&picture.picture(), capture_now());
        true
    }

    /// Deliveries the open camera dropped because every pool slot was
    /// held; `None` when no camera is open. For a failing test's message.
    pub fn dropped_deliveries(&self) -> Option<u64> {
        lock(&self.camera)
            .as_ref()
            .map(CaptureCamera::dropped_frames)
    }

    /// Reports `error` to the loop as the open camera's device error;
    /// `false` when no camera is open.
    pub fn fail(&self, error: StageError) -> bool {
        let mut camera = lock(&self.camera);
        let Some(camera) = camera.as_mut() else {
            return false;
        };
        camera.fail(error);
        true
    }

    /// The reopens asked of the open camera since the last call; none when
    /// no camera is open.
    pub fn take_reopens(&self) -> Vec<ReopenCause> {
        lock(&self.camera)
            .as_mut()
            .map_or_else(Vec::new, CaptureCamera::take_reopens)
    }

    /// Sets what the open camera's reopening getter says; nothing when no
    /// camera is open.
    pub fn set_reopening(&self, reopening: bool) {
        if let Some(camera) = lock(&self.camera).as_ref() {
            camera.set_reopening(reopening);
        }
    }
}

/// A device list the test may change between two starts.
pub type Devices = Arc<Mutex<Result<Vec<Device>, StageError>>>;

pub fn devices(list: Result<Vec<Device>, StageError>) -> Devices {
    Arc::new(Mutex::new(list))
}

pub fn device(id: &str) -> Device {
    Device {
        id: DeviceId(String::from(id)),
        name: String::from(id),
    }
}

/// A device whose name is not its id, for the tests that tell the two
/// apart.
pub fn named(id: &str, name: &str) -> Device {
    Device {
        id: DeviceId(String::from(id)),
        name: String::from(name),
    }
}

/// What `default_device` answers; `None` answers as the trait's default
/// does (the first listed device).
pub type DefaultDevice = Arc<Mutex<Option<Result<Option<DeviceId>, StageError>>>>;

/// A camera system over [`FakeCapture`] with a scripted device list. Every
/// device listed opens the fake's one device; the id asked for is recorded.
#[derive(Clone)]
pub struct TestCapture {
    pub inner: FakeCapture,
    pub devices: Devices,
    /// When set, `default_device` answers it and does not call `devices`.
    pub default: DefaultDevice,
    /// `open` hands back the camera and no receiver.
    pub no_receiver: bool,
    pub record: Record,
}

/// Holds the shared camera open; its drop closes it and counts the close.
/// `None` once `end` has taken the camera: an end is not a close.
pub struct Held(Option<Record>);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(record) = self.0.take() {
            let camera = lock(&record.camera).take();
            drop(camera);
            record.closes.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// Forwards to the fake's camera, which counts the end.
impl Ends for Held {
    fn end(mut self: Box<Self>, haste: Haste, now: Instant) -> Box<dyn Ending> {
        let camera = self.0.take().and_then(|record| lock(&record.camera).take());
        match camera {
            Some(camera) => Box::new(camera).end(haste, now),
            None => Box::new(()).end(haste, now),
        }
    }
}

impl Capture for TestCapture {
    type Camera = Held;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        self.record.lists.fetch_add(1, Ordering::SeqCst);
        lock(&self.devices).clone()
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        self.record.defaults.fetch_add(1, Ordering::SeqCst);
        if let Some(scripted) = lock(&self.default).clone() {
            return scripted;
        }
        Ok(self.devices()?.into_iter().next().map(|device| device.id))
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        self.inner.formats(device)
    }

    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(Held, Vec<FrameReceiver>), StageError> {
        self.record.opens.fetch_add(1, Ordering::SeqCst);
        lock(&self.record.requests).push((device.clone(), request));
        let (camera, receivers) = self.inner.open(&FakeCapture::device(), request)?;
        *lock(&self.record.camera) = Some(camera);
        let held = Held(Some(self.record.clone()));
        if self.no_receiver {
            return Ok((held, Vec::new()));
        }
        Ok((held, receivers))
    }

    fn access_status(&self) -> Access {
        self.inner.access_status()
    }

    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        self.inner.request_access(on_answer)
    }

    /// Kept by the inner fake: a test holding a clone of it calls
    /// `FakeCapture::arrive`.
    fn on_arrival(&self, notify: OnArrival) {
        self.inner.on_arrival(notify);
    }

    /// The fake camera's handle: the shared camera is the one `Held` keeps.
    fn reopener(&self, _: &Held) -> Option<Reopener> {
        lock(&self.record.camera)
            .as_ref()
            .and_then(|camera| self.inner.reopener(camera))
    }
}

/// A system that lists the fake's one device and opens it.
pub fn capture() -> TestCapture {
    TestCapture {
        inner: FakeCapture::new(),
        devices: devices(Ok(vec![Device {
            id: FakeCapture::device(),
            name: String::from("Fake camera"),
        }])),
        default: DefaultDevice::default(),
        no_receiver: false,
        record: Record::default(),
    }
}

pub fn repository_file(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

pub fn bundled_model() -> PathBuf {
    repository_file("models/yunet/face_detection_yunet_2023mar.onnx")
}

pub fn detector(runtime_library: PathBuf, model: PathBuf) -> DetectorSource {
    DetectorSource {
        runtime_library,
        model,
        model_sha256: YUNET_SHA256,
        rule: DetectionRule::default(),
    }
}

/// A transport maker that runs `script` on each fake transport it makes.
pub fn transport(
    script: impl Fn(&mut Transport) + Send + Sync + 'static,
) -> impl Fn(FrameSize) -> Result<Transport, StageError> + Send + Clone + 'static {
    let script = Arc::new(script);
    move |size| {
        let mut camera = Transport::new(size).expect("a staging buffer");
        script(&mut camera);
        Ok(camera)
    }
}

/// The bundled cover pictures decoded once per test process, with NO
/// whole-frame background: the tests of the two binaries that use this
/// source (`source` and `source_yunet`) never look at the picture, and a
/// background would be fitted to the frame size at every start, which in a
/// test build costs most of a start (the fit is a pixel loop).
fn artwork_without_background() -> Result<BundledArtwork, StageError> {
    static ARTWORK: OnceLock<Result<BundledArtwork, StageError>> = OnceLock::new();
    ARTWORK
        .get_or_init(|| {
            artwork::load().map(|artwork| BundledArtwork {
                covers: artwork.covers,
                backgrounds: artwork::Backgrounds::none(),
                own: artwork::OwnCovers::default(),
            })
        })
        .clone()
}

/// A source of `capture`, `detector` and the bundled cover pictures with no
/// whole-frame background, and no detector check. No background, because
/// fitting it at every start makes a start in a test build slow enough under
/// load to outlast a test's guard, and no test of the two binaries that use
/// this source (`source` and `source_yunet`) looks at the picture (one that
/// would builds its source with `Source::from_parts` and `artwork::load()`
/// itself). No check, because the binaries on fakes must not load ONNX
/// Runtime, and `onnx_runtime` keeps a loaded runtime for the
/// process whatever path is asked next.
pub fn source<M>(
    capture: TestCapture,
    detector: Result<DetectorSource, StageError>,
    make: M,
) -> Source<TestCapture, M> {
    Source::from_parts(capture, detector, artwork_without_background(), make)
        .without_detector_check()
}

pub fn start(source: &mut impl LoopSource) -> Result<Started, StageError> {
    source.start(UserSettings::default().pipeline(false))
}

/// The picture of a camera frame at the source's size.
pub fn camera_picture() -> FakePicture {
    FakePicture::marker(Layout::Bgra, FrameSize::new(1280, 720).unwrap())
}

/// Waits for the first status that `until` holds for, at most `GUARD` per
/// status change and `changes` changes. Every status update is a change.
/// With the product's limits the inference side's capture timeout is one
/// (every 167 ms when no frame is delivered), so `changes` is in effect a
/// bound in wall time: a test bounds what it expects in output passes
/// (`composed_frames`) and keeps `changes` for a loop that hangs. A source
/// with [`UNHURRIED`] gets no such tick: a status changes only when the
/// test delivers, so a caller that waits for a later compose reads its
/// baseline before it delivers, or the wait can run out its guard. A wait
/// that runs out its guard (a loop thread starved past it) costs one guard
/// and one more delivery; nothing is reset.
pub fn wait(started: &Started, until: impl FnMut(&Status) -> bool, changes: u64) -> Option<Status> {
    started.pipeline.wait_for_status(until, GUARD, changes)
}

/// An end of `Held` reaches the fake's camera, frees the device and is not
/// counted as a close.
#[test]
fn held_forwards_an_end_and_counts_no_close() {
    let system = capture();
    let request = CaptureRequest {
        output_size: FrameSize::new(64, 64).unwrap(),
        fps: std::num::NonZeroU32::new(30).unwrap(),
        consumers: std::num::NonZeroU8::MIN,
        when_gone: WhenGone::OpenDefault,
    };
    let (held, _receivers) = system.open(&FakeCapture::device(), request).unwrap();
    // An arbitrary origin; no assertion rests on the clock.
    let now = Instant::now();
    let mut ending = Box::new(held).end(Haste::Ordinary, now);
    assert_eq!(ending.state(now), EndState::Ended(How::ByItself));
    assert_eq!(system.inner.ends(), 1);
    assert_eq!(system.record.closes(), 0);
    // The device is free again, and a later camera's drop is a close.
    let (held, _receivers) = system.open(&FakeCapture::device(), request).unwrap();
    drop(held);
    assert_eq!(system.record.closes(), 1);
}
