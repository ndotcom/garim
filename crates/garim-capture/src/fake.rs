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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Instant;

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, StageError};

use crate::capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, END_FINAL_BOUND, EndState,
    Ending, Ends, Haste, How, OnArrival, RateRange, ReopenCause, Reopener, WhenGone,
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
    end_script: EndScript,
    end_calls: Arc<AtomicU64>,
    in_use: Arc<AtomicBool>,
    access: FakeAccess,
    no_reopener: bool,
    arrival: ArrivalSlot,
    /// How often `open_while` asks before it opens; `None`: once.
    asks: Option<u32>,
    /// The asks of `open_while` so far, of every clone.
    questions: Arc<AtomicU64>,
    left: LeftBehind,
}

/// What [`Capture::left_behind`] makes at each call
/// ([`FakeCapture::leaving_behind`]); `None` makes nothing.
#[derive(Clone, Default)]
struct LeftBehind(Option<Arc<MakeLeft>>);

type MakeLeft = dyn Fn(Instant) -> Option<Box<dyn Ending>> + Send + Sync;

/// Says whether a maker is kept, not what it is.
impl std::fmt::Debug for LeftBehind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("LeftBehind")
            .field(&self.0.is_some())
            .finish()
    }
}

/// How a [`FakeCamera`]'s [`Ends::end`] goes, set by
/// [`FakeCapture::ending`]. Whatever the script, `end` stops publishing at
/// once (every receiver is closed) and the device stays held, so a new
/// open is `Busy`, until the close the script plays returns. The ending
/// says `Ending` before that, and `NotEnded` from [`END_FINAL_BOUND`]
/// after the `now` given to `end`, by the `now` each poll passes. As with
/// a real close, dropping the ending stops only the watching: the close
/// still returns as scripted.
#[derive(Clone, Debug, Default)]
pub enum EndScript {
    /// The close returns inside `end` itself, so an ending that is never
    /// polled frees the device too.
    #[default]
    AtOnce,
    /// The close returns at the poll after this many polls; an ending
    /// dropped after that many polls frees the device as it drops, one
    /// dropped sooner never does (no poll is left to count).
    AfterPolls(u32),
    /// The close never returns: the device stays held for the life of the
    /// [`FakeCapture`], whether the ending is polled, kept or dropped.
    Never,
    /// The close returns at [`EndGate::release`], which frees the device
    /// whether or not the ending is still there or polled; the ending
    /// says `Ended` from its next poll on.
    HeldUntilReleased(EndGate),
}

/// The test's hold on endings scripted [`EndScript::HeldUntilReleased`].
/// A clone is the same gate.
#[derive(Clone, Debug, Default)]
pub struct EndGate(Arc<Mutex<GateState>>);

#[derive(Debug, Default)]
struct GateState {
    released: bool,
    /// The devices of the endings begun before the release.
    holds: Vec<Hold>,
}

impl EndGate {
    /// The scripted close returns: frees the device of every ending begun
    /// before this call, and makes every ending say `Ended` from its next
    /// poll on. A later release frees nothing more.
    pub fn release(&self) {
        let holds = {
            let mut state = self.lock();
            state.released = true;
            std::mem::take(&mut state.holds)
        };
        for hold in holds {
            hold.free();
        }
    }

    fn lock(&self) -> MutexGuard<'_, GateState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn released(&self) -> bool {
        self.lock().released
    }

    /// Frees `hold` at the release, or now if it has come.
    fn watch(&self, hold: &Hold) {
        let mut state = self.lock();
        if state.released {
            drop(state);
            hold.free();
        } else {
            state.holds.push(hold.clone());
        }
    }
}

/// An ended camera's hold on the fake device, freed at most once by
/// whichever comes first: the ending, its drop or its gate. A clone is
/// the same hold.
#[derive(Clone, Debug, Default)]
struct Hold(Arc<Mutex<Option<Arc<AtomicBool>>>>);

impl Hold {
    fn free(&self) {
        let in_use = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(in_use) = in_use {
            in_use.store(false, Ordering::SeqCst);
        }
    }
}

/// The [`Ending`] of a fake camera.
struct FakeEnding {
    script: EndScript,
    started: Instant,
    polls: u32,
    hold: Hold,
    ended: bool,
}

impl FakeEnding {
    /// Whether the scripted close has returned by the poll numbered `poll`.
    fn ends_by(&self, poll: u32) -> bool {
        match &self.script {
            EndScript::AtOnce => true,
            EndScript::AfterPolls(polls) => poll > *polls,
            EndScript::Never => false,
            EndScript::HeldUntilReleased(gate) => gate.released(),
        }
    }
}

impl Ending for FakeEnding {
    fn state(&mut self, now: Instant) -> EndState {
        if self.ended {
            return EndState::Ended(How::ByItself);
        }
        self.polls = self.polls.saturating_add(1);
        if self.ends_by(self.polls) {
            self.hold.free();
            self.ended = true;
            return EndState::Ended(How::ByItself);
        }
        if now.saturating_duration_since(self.started) >= END_FINAL_BOUND {
            EndState::NotEnded
        } else {
            EndState::Ending
        }
    }
}

/// Stops the watching only: a close that would have returned by the next
/// poll frees the device now (a gate frees its own at the release).
impl Drop for FakeEnding {
    fn drop(&mut self) {
        if !self.ended && self.ends_by(self.polls.saturating_add(1)) {
            self.hold.free();
        }
    }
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

    /// The same system, whose cameras end as `script` says from the next
    /// open on ([`EndScript::AtOnce`] unless set).
    pub fn ending(self, script: EndScript) -> FakeCapture {
        FakeCapture {
            end_script: script,
            ..self
        }
    }

    /// Calls of [`Ends::end`] on this system's cameras so far; a camera
    /// dropped without `end` is not counted.
    pub fn ends(&self) -> u64 {
        self.end_calls.load(Ordering::SeqCst)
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

    /// The same system, whose `open_while` asks its question `asks` times
    /// before it opens (once unless set); the first no gives the open up
    /// with `capture(Other)` and opens nothing, as a backend that gives up
    /// does. Zero asks nothing.
    pub fn asking(self, asks: u32) -> FakeCapture {
        FakeCapture {
            asks: Some(asks),
            ..self
        }
    }

    /// Asks of the question by `open_while` on this system so far, every
    /// clone's included.
    pub fn questions(&self) -> u64 {
        self.questions.load(Ordering::SeqCst)
    }

    /// The same system, whose `left_behind` returns what `make` makes,
    /// called anew at each call with that call's `now` (an ending cannot
    /// be cloned). Unless set, `left_behind` returns `None`, as an
    /// in-process system does.
    pub fn leaving_behind(
        self,
        make: impl Fn(Instant) -> Option<Box<dyn Ending>> + Send + Sync + 'static,
    ) -> FakeCapture {
        FakeCapture {
            left: LeftBehind(Some(Arc::new(make))),
            ..self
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
                    in_use: Some(in_use),
                    end_script: self.end_script.clone(),
                    end_calls: Arc::clone(&self.end_calls),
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

    /// Asks `wanted` as [`FakeCapture::asking`] says, each ask counted
    /// ([`FakeCapture::questions`]), all before the open; then `open`.
    fn open_while(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
        wanted: &dyn Fn() -> bool,
    ) -> Result<(FakeCamera, Vec<FrameReceiver>), StageError> {
        for _ in 0..self.asks.unwrap_or(1) {
            self.questions.fetch_add(1, Ordering::SeqCst);
            if !wanted() {
                return Err(StageError::capture(CaptureErrorKind::Other));
            }
        }
        self.open(device, request)
    }

    /// What [`FakeCapture::leaving_behind`] makes; `None` unless set.
    fn left_behind(&self, now: Instant) -> Option<Box<dyn Ending>> {
        self.left.0.as_ref().and_then(|make| make(now))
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
    /// The device's flag; taken by [`Ends::end`], which clears it as its
    /// script says.
    in_use: Option<Arc<AtomicBool>>,
    end_script: EndScript,
    end_calls: Arc<AtomicU64>,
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
        if let Some(in_use) = &self.in_use {
            in_use.store(false, Ordering::SeqCst);
        }
    }
}

/// Counted ([`FakeCapture::ends`]); goes as the system's [`EndScript`]
/// says. The publisher is dropped here, before the script decides
/// anything, as every backend stops publishing when an end is asked.
impl Ends for FakeCamera {
    fn end(mut self: Box<Self>, _haste: Haste, now: Instant) -> Box<dyn Ending> {
        self.end_calls.fetch_add(1, Ordering::SeqCst);
        let hold = Hold(Arc::new(Mutex::new(self.in_use.take())));
        if let EndScript::HeldUntilReleased(gate) = &self.end_script {
            gate.watch(&hold);
        }
        let mut ending = FakeEnding {
            script: self.end_script.clone(),
            started: now,
            polls: 0,
            hold,
            ended: false,
        };
        drop(self);
        if matches!(ending.script, EndScript::AtOnce) {
            let _ = ending.state(now);
        }
        Box::new(ending)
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

/// The capture process's ring (ADR-0032) with the child's writer on one
/// side and the host's per-frame take on the other, for the benchmark and
/// the allocation test: [`ProcessRing::publish`] is what the child does
/// per frame and [`ProcessRing::take`] what the host's reader thread does
/// (the same function). Allocates only in [`ProcessRing::new`].
pub struct ProcessRing {
    words: Box<[AtomicU64]>,
    size: FrameSize,
    publisher: Publisher,
    cursor: crate::process::reader::Cursor,
    key: Option<(u64, u64)>,
}

impl ProcessRing {
    /// A ring for frames of `size` (its width even), with one consumer.
    pub fn new(size: FrameSize) -> Option<(ProcessRing, FrameReceiver)> {
        let length = crate::process::ring::words_for(size)?;
        let words: Box<[AtomicU64]> = (0..length).map(|_| AtomicU64::new(0)).collect();
        crate::process::ring::init(&words, size, 1);
        let (publisher, mut receivers) = hand_off(size, NonZeroU8::MIN, None).ok()?;
        let ring = ProcessRing {
            words,
            size,
            publisher,
            cursor: crate::process::reader::Cursor {
                n: 0,
                time: CaptureTime::from_duration(std::time::Duration::ZERO),
            },
            key: None,
        };
        Some((ring, receivers.pop()?))
    }

    /// The child's step: publishes `frame` (of the ring's size) into the
    /// ring; false when it does not fit.
    pub fn publish(&mut self, frame: &garim_core::Frame<'_>) -> bool {
        crate::process::ring::Writer::new(&self.words, self.size, 1)
            .is_some_and(|mut writer| writer.publish(frame, 1, || {}))
    }

    /// The host's step: the newest publication into the pool and to the
    /// consumer, with the host's clock at `now`; true when a frame was
    /// handed on.
    pub fn take(&mut self, now: CaptureTime) -> bool {
        let Some(reader) = crate::process::ring::Reader::new(&self.words, self.size) else {
            return false;
        };
        let taken = crate::process::reader::take_frame(
            &reader,
            &mut self.publisher,
            &mut self.cursor,
            &mut self.key,
            1,
            &|| now,
        );
        taken == crate::process::reader::Taken::Handed
    }
}

/// One process camera over the capture process's in-memory fakes, its
/// reader thread's turns run on the caller's thread, for the allocation
/// test: [`ProcessTurns::child_publishes`] is the child's side (outside
/// what is counted) and [`ProcessTurns::turn_and_take`] one whole turn of
/// the reader and the consumer's take. Dropping it ends the camera in
/// haste and joins the fake child's threads.
pub struct ProcessTurns {
    clock: crate::process::fake::FakeClock,
    backend: crate::process::fake::FakeBackend,
    camera: Option<crate::process::host::ProcessCamera<crate::process::fake::FakeBackend>>,
    reader: crate::process::reader::ReaderThread<
        crate::process::fake::FakeBackend,
        crate::process::fake::FakeListing,
    >,
    receiver: FrameReceiver,
    size: FrameSize,
    picture: garim_core::FrameBuffer,
}

impl ProcessTurns {
    /// A camera of frames of `size` (its width even), opened.
    pub fn new(size: FrameSize) -> Option<ProcessTurns> {
        use crate::process::fake::{FakeBackend, FakeClock, FakeListing, FakeSystem};
        let clock = FakeClock::new(std::time::Duration::from_secs(100));
        let backend = FakeBackend::new(&clock, 64);
        let capture = crate::process::host::ProcessCapture::new(
            backend.clone(),
            FakeListing::new(),
            clock.as_clock(),
            std::time::Duration::from_secs(15),
        );
        let request = CaptureRequest {
            output_size: size,
            fps: std::num::NonZeroU32::MIN,
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::NotFound,
        };
        let (camera, reader, mut receivers) = capture
            .open_unstarted(&FakeSystem::device(), request)
            .ok()?;
        let picture = garim_core::FrameBuffer::new(garim_core::PixelFormat::Bgra8, size).ok()?;
        Some(ProcessTurns {
            clock,
            backend,
            camera: Some(camera),
            reader,
            receiver: receivers.pop()?,
            size,
            picture,
        })
    }

    /// The child's side: a frame published into its ring, stamped a
    /// millisecond later, and its `FramePublished` record sent (macOS'
    /// form, which goes through the reader's record decoder).
    pub fn child_publishes(&mut self) {
        let child = self.backend.child(0);
        self.clock.advance(std::time::Duration::from_millis(1));
        let words = crate::process::seams::Region::words(&*child.region);
        let frame = self
            .picture
            .frame(garim_core::CaptureGeneration::next(), 0, self.clock.now());
        let start = crate::process::ring::start_value(words);
        let published = start
            .and_then(|start| crate::process::ring::Writer::new(words, self.size, start))
            .is_some_and(|mut writer| writer.publish(&frame, 1, || {}));
        if published {
            let _ = child.send(&crate::process::records::Record::FramePublished);
        }
    }

    /// One turn of the reader thread, then the consumer's take; true when a
    /// frame reached the consumer.
    pub fn turn_and_take(&mut self) -> bool {
        self.reader.turn();
        self.receiver.next_frame(std::time::Duration::ZERO).is_ok()
    }
}

impl Drop for ProcessTurns {
    fn drop(&mut self) {
        if let Some(camera) = self.camera.take() {
            let now = Instant::now();
            let mut ending = Box::new(camera).end(Haste::Leaving, now);
            while !matches!(ending.state(now), EndState::Ended(_)) {
                std::thread::yield_now();
            }
        }
        self.backend.join_children();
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

    fn request() -> CaptureRequest {
        CaptureRequest {
            output_size: FrameSize::new(64, 64).unwrap(),
            fps: std::num::NonZeroU32::MIN,
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::NotFound,
        }
    }

    #[test]
    fn open_while_asks_once_by_default_and_opens_on_a_yes() {
        let capture = FakeCapture::new();
        let opened = capture.open_while(&FakeCapture::device(), request(), &|| true);
        assert!(opened.is_ok());
        assert_eq!(capture.questions(), 1);
    }

    #[test]
    fn open_while_gives_up_at_the_first_no_and_opens_nothing() {
        let capture = FakeCapture::new().asking(3);
        let asks = std::cell::Cell::new(0);
        let once_yes = || {
            asks.set(asks.get() + 1);
            asks.get() == 1
        };
        let error = capture
            .open_while(&FakeCapture::device(), request(), &once_yes)
            .unwrap_err();
        assert_eq!(error, StageError::capture(CaptureErrorKind::Other));
        assert_eq!((asks.get(), capture.questions()), (2, 2));
        // The device was not taken.
        assert!(capture.open(&FakeCapture::device(), request()).is_ok());
    }

    #[test]
    fn open_while_asks_as_often_as_scripted_and_clones_share_the_count() {
        let capture = FakeCapture::new().asking(2);
        let clone = capture.clone();
        assert!(
            clone
                .open_while(&FakeCapture::device(), request(), &|| true)
                .is_ok()
        );
        assert_eq!(capture.questions(), 2);
    }

    #[test]
    fn left_behind_is_none_by_default_and_made_anew_at_each_call() {
        // An arbitrary origin; no assertion rests on the clock.
        let now = Instant::now();
        assert!(FakeCapture::new().left_behind(now).is_none());
        let capture = FakeCapture::new().leaving_behind(|started| {
            Some(Box::new(FakeEnding {
                script: EndScript::Never,
                started,
                polls: 0,
                hold: Hold::default(),
                ended: false,
            }))
        });
        for _ in 0..2 {
            let mut left = capture.left_behind(now).unwrap();
            assert_eq!(left.state(now), EndState::Ending);
            assert_eq!(left.state(now + END_FINAL_BOUND), EndState::NotEnded);
        }
    }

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

    /// Each script, polled at the time it is given; `start` is an
    /// arbitrary origin on which no assertion rests.
    #[test]
    fn the_fake_ends_as_scripted() {
        let start = Instant::now();
        let later = start + END_FINAL_BOUND;

        let capture = FakeCapture::new();
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert_eq!(ending.state(start), EndState::Ended(How::ByItself));

        let capture = FakeCapture::new().ending(EndScript::AfterPolls(2));
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert_eq!(ending.state(start), EndState::Ending);
        assert_eq!(ending.state(later), EndState::NotEnded);
        assert_eq!(ending.state(later), EndState::Ended(How::ByItself));
        assert_eq!(ending.state(start), EndState::Ended(How::ByItself));

        let capture = FakeCapture::new().ending(EndScript::Never);
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert_eq!(ending.state(start), EndState::Ending);
        for _ in 0..3 {
            assert_eq!(ending.state(later), EndState::NotEnded);
        }

        let gate = EndGate::default();
        let capture = FakeCapture::new().ending(EndScript::HeldUntilReleased(gate.clone()));
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert_eq!(ending.state(start), EndState::Ending);
        assert_eq!(ending.state(later), EndState::NotEnded);
        gate.release();
        assert_eq!(ending.state(later), EndState::Ended(How::ByItself));
    }

    #[test]
    fn an_end_is_counted_apart_from_a_drop() {
        let capture = FakeCapture::new();
        drop(opened(&capture));
        assert_eq!(capture.ends(), 0);
        let size = FrameSize::new(64, 64).unwrap();
        let (camera, mut receivers) = open_fake(&capture, size, NonZeroU8::MIN).unwrap();
        let _ending = Box::new(camera).end(Haste::Ordinary, Instant::now());
        // A clone is the same system.
        assert_eq!(capture.clone().ends(), 1);
        // The publisher went with the end: the receiver is closed.
        let closed = receivers[0].next_frame(std::time::Duration::ZERO);
        assert_eq!(
            closed.err(),
            Some(StageError::capture(CaptureErrorKind::Other))
        );
    }

    #[test]
    fn a_new_open_is_busy_until_the_scripted_end() {
        let busy = Some(StageError::capture(CaptureErrorKind::Busy));
        let size = FrameSize::new(64, 64).unwrap();
        let start = Instant::now();
        let gate = EndGate::default();
        let capture = FakeCapture::new().ending(EndScript::HeldUntilReleased(gate.clone()));
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert_eq!(open_fake(&capture, size, NonZeroU8::MIN).err(), busy);
        assert_eq!(ending.state(start), EndState::Ending);
        assert_eq!(open_fake(&capture, size, NonZeroU8::MIN).err(), busy);
        gate.release();
        // The release frees the device, before any poll sees it: the close
        // returned. The poll that follows must not free a later camera's.
        let camera = opened(&capture);
        assert_eq!(ending.state(start), EndState::Ended(How::ByItself));
        assert_eq!(open_fake(&capture, size, NonZeroU8::MIN).err(), busy);
        // `AtOnce` (a fresh system's script) frees the device inside `end`,
        // with no poll at all.
        drop(camera);
        let capture = FakeCapture::new();
        let _never_polled = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert!(open_fake(&capture, size, NonZeroU8::MIN).is_ok());
    }

    /// A real close goes on after its ending is dropped, and the device is
    /// free when it returns: here, when the gate is released.
    #[test]
    fn a_dropped_fake_ending_frees_the_device_when_its_gate_is_released() {
        let busy = Some(StageError::capture(CaptureErrorKind::Busy));
        let size = FrameSize::new(64, 64).unwrap();
        let gate = EndGate::default();
        let capture = FakeCapture::new().ending(EndScript::HeldUntilReleased(gate.clone()));
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, Instant::now());
        assert_eq!(ending.state(Instant::now()), EndState::Ending);
        drop(ending);
        assert_eq!(open_fake(&capture, size, NonZeroU8::MIN).err(), busy);
        gate.release();
        let camera = opened(&capture);
        // A second release frees nothing: the camera opened since keeps it.
        gate.release();
        assert_eq!(open_fake(&capture, size, NonZeroU8::MIN).err(), busy);
        drop(camera);
    }

    #[test]
    fn a_never_ending_fake_stays_busy() {
        let busy = Some(StageError::capture(CaptureErrorKind::Busy));
        let size = FrameSize::new(64, 64).unwrap();
        let capture = FakeCapture::new().ending(EndScript::Never);
        let start = Instant::now();
        let mut ending = Box::new(opened(&capture)).end(Haste::Ordinary, start);
        assert_eq!(ending.state(start + END_FINAL_BOUND), EndState::NotEnded);
        drop(ending);
        assert_eq!(open_fake(&capture, size, NonZeroU8::MIN).err(), busy);
    }

    #[test]
    fn the_handle_is_send() {
        fn send<T: Send>() {}
        send::<crate::capture::Reopener>();
    }
}
