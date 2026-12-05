// SPDX-License-Identifier: GPL-3.0-or-later
//! The harness the pipeline tests share: a fake capture camera, a scripted
//! detector, a scripted cover over the real `FrameCover`, and the fake
//! virtual camera with its observer.
//!
//! Frames are synthetic: a one-pixel checkerboard of two marker colours,
//! with the frame number in the top-left pixel. A face box is "bare" where
//! an output pixel equals the camera pixel at that position: a fill, a
//! blur of the checkerboard and the neutral frame never do. The scripts
//! read the frame number from the frame itself, so a frame skipped by the
//! newest-wins hand-offs cannot shift the script.
//!
//! Pacing (no sleep, no clock): deliver one frame, wait on the observer
//! until one more frame was sent, assert, deliver the next. The guard of
//! every wait only fails a test that would otherwise hang.

use std::num::NonZeroU8;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use garim_app::keeper::{LoopSignals, LoopSource, Started};
use garim_app::pipeline::{
    Clock, Detect, Landmarks, Limits, Pipeline, Preview, PreviewImage, PreviewReader, Settings,
    Status,
};
use garim_app::platform::{self, ThreadClass};
use garim_capture::fake::{
    FakeCamera as CaptureCamera, FakeCapture, FakePicture, Layout, open_fake,
};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverMargin, CoverStyle, FaceLandmarks, FaceLostSetting, Frame,
    FrameMut, FrameSize, LandmarkPoint, MESH_POINTS, MeshPoint, PixelRect, PolicyConfig, Recovery,
    Stage, StageError,
};
use garim_render::{
    Artwork, Bgr, CoverArtwork, EmojiChoice, FrameCover, MosaicSize, RenderSettings,
};
use garim_vcam::fake::{FakeCamera as VirtualCamera, FakeDriver, Sent, SentObserver};
use garim_vcam::{ReaderCount, SessionState, Signals, VirtualCamera as _};
use garim_vision::{Detection, LandmarkCrop};

/// Bounds every wait; reaching it fails the test.
pub const GUARD: Duration = Duration::from_secs(5);

pub const WIDTH: u32 = 128;
pub const HEIGHT: u32 = 72;

/// The two checkerboard colours of the camera picture.
pub const MARKER: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];
pub const MARKER_TWO: [u8; 4] = [0x66, 0x44, 0x22, 0xFF];
/// Second byte of the top-left pixel, which says the pixel holds a frame
/// number.
const TAG: u8 = 0xA7;
pub const NEUTRAL: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];
pub const COLOUR: Bgr = Bgr {
    blue: 0xE0,
    green: 0x10,
    red: 0xC0,
};
pub const OTHER_COLOUR: Bgr = Bgr {
    blue: 0x20,
    green: 0xD0,
    red: 0x40,
};

/// Non-watchdog tests: no watchdog frame can come within the guard.
pub const PACED: Limits = Limits {
    capture_timeout: Duration::from_secs(30),
    output_limit: Duration::from_secs(60),
};

/// Watchdog tests: neutral frames come by themselves.
pub const WATCHDOG: Limits = Limits {
    capture_timeout: Duration::from_millis(50),
    output_limit: Duration::from_millis(100),
};

pub fn size() -> FrameSize {
    FrameSize::new(WIDTH, HEIGHT).unwrap()
}

pub fn at(millis: u64) -> CaptureTime {
    CaptureTime::from_duration(Duration::from_millis(millis))
}

pub fn rect(x: i32, y: i32, side: u32) -> PixelRect {
    PixelRect {
        x,
        y,
        width: side,
        height: side,
    }
}

/// The face most tests use, away from the tagged corner even when held.
pub fn face_a() -> PixelRect {
    rect(56, 30, 12)
}

pub fn face_b() -> PixelRect {
    rect(96, 30, 12)
}

pub fn render(colour: Bgr) -> RenderSettings {
    RenderSettings {
        style: CoverStyle::WholeFace,
        colour,
        mosaic: MosaicSize::Medium,
        emoji: EmojiChoice::default(),
        keep_covered: false,
        mask_hold: false,
    }
}

/// A 1x1 opaque picture as mask and every emoji: these tests draw 얼굴
/// 전체, so the artwork is never drawn.
pub fn artwork() -> CoverArtwork {
    let picture = Arc::new(Artwork::new(1, vec![0x80, 0x80, 0x80, 0xFF]).unwrap());
    CoverArtwork {
        mask: Arc::clone(&picture),
        emoji: std::array::from_fn(|_| Arc::clone(&picture)),
        whole_frame: None,
    }
}

pub fn settings(face_lost: FaceLostSetting) -> Settings {
    Settings {
        face_lost,
        margin: CoverMargin::Generous,
        render: render(COLOUR),
    }
}

/// [`settings`] under the health-mask style with its hold switched on:
/// the settings under which the loop runs landmarks.
pub fn mask_hold_settings() -> Settings {
    let mut settings = settings(FaceLostSetting::StrongBlur);
    settings.render.style = CoverStyle::Mask;
    settings.render.mask_hold = true;
    settings
}

/// The camera pixel at (`x`, `y`) of frame `n`.
pub fn camera_pixel(n: u32, x: u32, y: u32) -> [u8; 4] {
    if (x, y) == (0, 0) {
        let [low, high, ..] = n.to_le_bytes();
        return [low, TAG, high, 0xFF];
    }
    if (x + y).is_multiple_of(2) {
        MARKER
    } else {
        MARKER_TWO
    }
}

/// Frame `n` as the camera delivers it, of `source` size: the output-size
/// picture centred in it, as the capture crops it.
pub fn picture(n: u32, source: FrameSize) -> FakePicture {
    let top = (source.height().saturating_sub(HEIGHT) / 2) & !1;
    FakePicture::from_fn(Layout::Bgra, source, move |_, row, column| {
        let (x, channel) = (column as u32 / 4, column % 4);
        let y = (row as u32).wrapping_sub(top);
        if y >= HEIGHT || x >= WIDTH {
            return MARKER[channel];
        }
        camera_pixel(n, x, y)[channel]
    })
}

/// The colour of the moving square of [`moving_picture`].
pub const MOVING: [u8; 4] = [0x30, 0xC0, 0xF0, 0xFF];

/// Where the moving square of frame `n` stands: 16 px, centred in height,
/// crossing the picture from left to right and back, one pixel a frame.
pub fn moving_face(n: u32) -> PixelRect {
    let side = 16;
    let span = WIDTH - side;
    let step = n % (2 * span);
    let x = if step < span { step } else { 2 * span - step };
    rect(x as i32, ((HEIGHT - side) / 2) as i32, side)
}

/// Frame `n` at the default size: the checkerboard of [`picture`], its
/// frame number in the top-left pixel, with a square in [`MOVING`] at
/// [`moving_face`]`(n)`, which never covers that pixel.
pub fn moving_picture(n: u32) -> FakePicture {
    let face = moving_face(n);
    FakePicture::from_fn(Layout::Bgra, size(), move |_, row, column| {
        let (x, y, channel) = (column as i32 / 4, row as i32, column % 4);
        let inside = (face.x..face.x + face.width as i32).contains(&x)
            && (face.y..face.y + face.height as i32).contains(&y);
        if inside {
            MOVING[channel]
        } else {
            camera_pixel(n, x as u32, y as u32)[channel]
        }
    })
}

/// The frame number of a BGRA plane whose first pixel carries one.
pub fn frame_number(bytes: &[u8]) -> Option<u32> {
    match bytes.get(..4)? {
        [low, TAG, high, 0xFF] => Some(u32::from_le_bytes([*low, *high, 0, 0])),
        _ => None,
    }
}

fn pixel(sent: &Sent, x: u32, y: u32) -> [u8; 4] {
    let at = 4 * (y * WIDTH + x) as usize;
    let mut out = [0; 4];
    out.copy_from_slice(&sent.bytes[at..at + 4]);
    out
}

/// Pixels of `area` in `sent` equal to frame `n`'s camera pixel there.
pub fn bare_pixels(sent: &Sent, n: u32, area: PixelRect) -> usize {
    let mut bare = 0;
    for y in area.y as u32..area.y as u32 + area.height {
        for x in area.x as u32..area.x as u32 + area.width {
            bare += usize::from(pixel(sent, x, y) == camera_pixel(n, x, y));
        }
    }
    bare
}

/// Whether every pixel of `area` is `colour`.
pub fn filled(sent: &Sent, area: PixelRect, colour: Bgr) -> bool {
    let want = [colour.blue, colour.green, colour.red, 0xFF];
    (area.y as u32..area.y as u32 + area.height)
        .all(|y| (area.x as u32..area.x as u32 + area.width).all(|x| pixel(sent, x, y) == want))
}

/// Whether `sent` is the neutral frame, every pixel of it.
pub fn is_neutral(sent: &Sent) -> bool {
    sent.policy == garim_core::PolicyOutput::Neutral
        && sent.bytes.as_chunks::<4>().0.iter().all(|p| *p == NEUTRAL)
}

/// A preview picture as a record of what was sent under `policy`, so the
/// checks on sent frames apply to it.
pub fn as_sent(image: &PreviewImage, policy: garim_core::PolicyOutput) -> Sent {
    Sent {
        policy,
        fallback: None,
        bytes: image.rows().flatten().copied().collect(),
    }
}

/// A detector step for one frame.
#[derive(Clone, Copy, Debug)]
pub enum Step {
    /// Return these faces.
    Faces([Option<PixelRect>; 2]),
    /// Wait until released, then return these faces.
    Hold([Option<PixelRect>; 2]),
    Fail(StageError),
    Panic,
}

pub const NOTHING: Step = Step::Faces([None, None]);

pub fn one(face: PixelRect) -> Step {
    Step::Faces([Some(face), None])
}

/// A cover step for one frame.
#[derive(Clone, Copy, Debug)]
pub enum CoverStep {
    Draw,
    /// Wait until released, then draw.
    Hold,
    Panic,
}

pub type Script<T> = Arc<dyn Fn(u32) -> T + Send + Sync>;

pub fn script<T>(step: impl Fn(u32) -> T + Send + Sync + 'static) -> Script<T> {
    Arc::new(step)
}

/// What a scripted stage did, shared with the test.
pub struct Probe {
    state: Mutex<ProbeState>,
    changed: Condvar,
    /// The stage thread's allocation count at each frame number's call.
    readings: [AtomicU64; 64],
    counter: Option<fn() -> u64>,
    /// The crops a scripted landmarker was handed, in order: a fixed array,
    /// so recording allocates nothing. Test-only: the product keeps no
    /// crop past its frame.
    crops: Mutex<([Option<Crop>; 64], usize)>,
}

/// One crop a landmark run was handed, with the number of its frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub frame: u32,
    pub centre: [f32; 2],
    pub size: [f32; 2],
    /// Cosine and sine of the crop's rotation.
    pub direction: [f32; 2],
}

impl Crop {
    /// Whether this is the crop the follower makes from `face`'s detection
    /// (`garim-vision`'s `detection_crop`: the box's centre, 1.5 times its
    /// sides, upright for the harness's detections, whose eyes coincide).
    pub fn is_detection_crop_of(&self, face: PixelRect) -> bool {
        let (width, height) = (face.width as f32, face.height as f32);
        let centre = [face.x as f32 + 0.5 * width, face.y as f32 + 0.5 * height];
        self.centre == centre && self.size == [1.5 * width, 1.5 * height]
    }
}

#[derive(Default)]
struct ProbeState {
    calls: u64,
    /// Bit `n` set once frame `n` (below 64) reached the stage.
    seen: u64,
    builds: u64,
    alive: u64,
    holds: u64,
    releases: u64,
}

impl Probe {
    fn new(counter: Option<fn() -> u64>) -> Arc<Probe> {
        Arc::new(Probe {
            state: Mutex::new(ProbeState::default()),
            changed: Condvar::new(),
            readings: std::array::from_fn(|_| AtomicU64::new(0)),
            counter,
            crops: Mutex::new(([None; 64], 0)),
        })
    }

    /// Records `crop` for frame `n`; past 64 crops nothing more is kept.
    fn record_crop(&self, n: u32, crop: LandmarkCrop) {
        let (centre, size, direction) = crop.parts();
        let mut crops = self.crops.lock().unwrap_or_else(PoisonError::into_inner);
        let (list, count) = &mut *crops;
        if let Some(slot) = list.get_mut(*count) {
            *slot = Some(Crop {
                frame: n,
                centre,
                size,
                direction,
            });
            *count += 1;
        }
    }

    /// Every crop recorded so far, in order.
    pub fn crops(&self) -> Vec<Crop> {
        let crops = self.crops.lock().unwrap_or_else(PoisonError::into_inner);
        crops.0.iter().flatten().copied().collect()
    }

    /// The crops recorded for frame `n`, in order.
    pub fn crops_of(&self, n: u32) -> Vec<Crop> {
        let crops = self.crops();
        crops.into_iter().filter(|crop| crop.frame == n).collect()
    }

    fn lock(&self) -> MutexGuard<'_, ProbeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut ProbeState)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }

    fn wait(&self, until: impl Fn(&ProbeState) -> bool) {
        let state = self.lock();
        let (guard, wait) = self
            .changed
            .wait_timeout_while(state, GUARD, |state| !until(state))
            .unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        assert!(!wait.timed_out(), "a scripted stage did not get there");
    }

    /// Called on the stage's thread at every call; allocates nothing.
    fn enter(&self, n: u32) {
        if let (Some(counter), Some(reading)) = (self.counter, self.readings.get(n as usize)) {
            reading.store(counter(), Ordering::SeqCst);
        }
        self.change(|state| {
            state.calls += 1;
            state.seen |= 1u64.checked_shl(n).unwrap_or(0);
        });
    }

    /// Blocks until the test releases this hold.
    fn hold(&self) {
        let mut state = self.lock();
        let index = state.holds;
        state.holds += 1;
        self.changed.notify_all();
        let (guard, wait) = self
            .changed
            .wait_timeout_while(state, GUARD, |state| state.releases <= index)
            .unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        assert!(!wait.timed_out(), "a held stage was never released");
    }

    /// Lets the oldest unreleased hold go on.
    pub fn release(&self) {
        self.change(|state| state.releases += 1);
    }

    fn release_all(&self) {
        self.change(|state| state.releases = u64::MAX);
    }

    pub fn calls(&self) -> u64 {
        self.lock().calls
    }

    pub fn builds(&self) -> u64 {
        self.lock().builds
    }

    pub fn alive(&self) -> u64 {
        self.lock().alive
    }

    pub fn reading(&self, n: u32) -> u64 {
        self.readings[n as usize].load(Ordering::SeqCst)
    }

    pub fn wait_frame(&self, n: u32) {
        self.wait(|state| state.seen & (1 << n) != 0);
    }

    /// Waits until `holds` holds were entered.
    pub fn wait_held(&self, holds: u64) {
        self.wait(|state| state.holds >= holds);
    }
}

pub struct ScriptedDetector {
    script: Script<Step>,
    probe: Arc<Probe>,
    out: Vec<Detection>,
}

pub fn detection(face: PixelRect) -> Detection {
    let centre = LandmarkPoint {
        x: face.x + face.width as i32 / 2,
        y: face.y + face.height as i32 / 2,
    };
    let landmarks = FaceLandmarks {
        right_eye: centre,
        left_eye: centre,
        nose_tip: centre,
        mouth_right: centre,
        mouth_left: centre,
    };
    Detection::new(face, 0.9, landmarks).unwrap()
}

impl Detect for ScriptedDetector {
    fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
        let n = frame.row(0).and_then(frame_number).unwrap_or(0);
        self.probe.enter(n);
        let faces = match (self.script)(n) {
            Step::Faces(faces) => faces,
            Step::Hold(faces) => {
                self.probe.hold();
                faces
            }
            Step::Fail(error) => return Err(error),
            Step::Panic => panic!("scripted detector panic"),
        };
        self.out.clear();
        self.out.extend(faces.into_iter().flatten().map(detection));
        Ok(&self.out)
    }
}

impl Drop for ScriptedDetector {
    fn drop(&mut self) {
        self.probe.change(|state| state.alive -= 1);
    }
}

pub struct ScriptedCover {
    inner: FrameCover,
    script: Script<CoverStep>,
    probe: Arc<Probe>,
}

impl Cover for ScriptedCover {
    fn cover(&mut self, input: &CoverInput<'_>, out: FrameMut<'_>) -> Result<(), StageError> {
        let n = input.frame().row(0).and_then(frame_number).unwrap_or(0);
        self.probe.enter(n);
        match (self.script)(n) {
            CoverStep::Draw => {}
            CoverStep::Hold => self.probe.hold(),
            CoverStep::Panic => panic!("scripted cover panic"),
        }
        self.inner.cover(input, out)
    }
}

impl Drop for ScriptedCover {
    fn drop(&mut self) {
        self.probe.change(|state| state.alive -= 1);
    }
}

/// A landmark step for one frame.
#[derive(Clone, Copy, Debug)]
pub enum LandmarkStep {
    /// Points and a presence logit above 0.
    Present,
    /// Points and a presence logit below 0: not present.
    Absent,
    Fail(StageError),
    PanicInRun,
    /// Present; then `frame_done` panics.
    PanicInFrameDone,
    /// Wait until released, then present.
    Hold,
}

/// Where the scripted landmarker puts its points, from the centre of the
/// crop it was handed: so the crop the follower makes from them (centred on
/// their bounds) differs from the detection crop of the same face.
const POINTS_OFFSET: [f32; 2] = [3.0, 2.0];

/// A landmark model scripted by frame number, as [`ScriptedDetector`] is.
pub struct ScriptedLandmarker {
    script: Script<LandmarkStep>,
    probe: Arc<Probe>,
    /// The frame of the last run, for `frame_done`'s step.
    current: Option<u32>,
}

/// 478 finite points around `crop`'s centre moved by [`POINTS_OFFSET`], a
/// quarter of the crop's width out to each side, the eye-line points 33 and
/// 263 level.
fn write_points(crop: LandmarkCrop, out: &mut [MeshPoint; MESH_POINTS]) {
    let ([x, y], [width, _], _) = crop.parts();
    let (x, y, s) = (x + POINTS_OFFSET[0], y + POINTS_OFFSET[1], width / 4.0);
    for (i, point) in out.iter_mut().enumerate() {
        let dx = if i % 2 == 0 { -s } else { s };
        let dy = if (i / 2) % 2 == 0 { -s } else { s };
        *point = MeshPoint {
            x: x + dx,
            y: y + dy,
            z: 0.0,
        };
    }
    out[33] = MeshPoint {
        x: x - s,
        y,
        z: 0.0,
    };
    out[263] = MeshPoint {
        x: x + s,
        y,
        z: 0.0,
    };
}

impl Landmarks for ScriptedLandmarker {
    fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError> {
        let n = frame.row(0).and_then(frame_number).unwrap_or(0);
        self.current = Some(n);
        self.probe.enter(n);
        self.probe.record_crop(n, crop);
        let logit = match (self.script)(n) {
            LandmarkStep::Present | LandmarkStep::PanicInFrameDone => 5.0,
            LandmarkStep::Absent => -5.0,
            LandmarkStep::Fail(error) => return Err(error),
            LandmarkStep::PanicInRun => panic!("scripted landmarker panic"),
            LandmarkStep::Hold => {
                self.probe.hold();
                5.0
            }
        };
        write_points(crop, out);
        Ok(logit)
    }

    fn frame_done(&mut self) {
        let step = self.current.take().map(|n| (self.script)(n));
        if matches!(step, Some(LandmarkStep::PanicInFrameDone)) {
            panic!("scripted landmarker panic in frame_done");
        }
    }
}

impl Drop for ScriptedLandmarker {
    fn drop(&mut self) {
        self.probe.change(|state| state.alive -= 1);
    }
}

pub const POSE_RETRY: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Retry,
};

pub const POSE_RESTART: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Restart,
};

pub const POSE_FATAL: StageError = StageError {
    stage: Stage::Pose,
    recovery: Recovery::Fatal,
};

pub const DETECT_RESTART: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Restart,
};

pub const DETECT_RETRY: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Retry,
};

pub const RENDER_RESTART: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Restart,
};

pub const OUTPUT_FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

pub const OUTPUT_RETRY: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Retry,
};

/// What [`Setup::camera`] runs on the virtual camera before the loop.
pub type CameraScript = Box<dyn FnOnce(&mut VirtualCamera) + Send>;

/// A script for [`Setup::camera`] that hands the virtual camera's driver
/// handle to the test, present or gone from the start. The slot is filled
/// before [`Setup::start`] returns.
pub fn driven(present: bool) -> (CameraScript, Arc<OnceLock<FakeDriver>>) {
    let slot = Arc::new(OnceLock::new());
    let filled = Arc::clone(&slot);
    let script = Box::new(move |camera: &mut VirtualCamera| {
        let driver = camera.driver();
        driver.set_present(present);
        let _ = filled.set(driver);
    });
    (script, slot)
}

/// How to start a harness; `Setup::default()` is a working pipeline.
pub struct Setup {
    pub detect: Script<Step>,
    pub cover: Script<CoverStep>,
    /// Build `k` (from 0) of the detector fails with this, if any.
    pub detector_builds: Script<Option<StageError>>,
    pub cover_builds: Script<Option<StageError>>,
    pub camera_fails: Option<StageError>,
    /// Scripts the virtual camera before it goes to the output thread.
    pub camera: Box<dyn FnOnce(&mut VirtualCamera) + Send>,
    pub settings: Settings,
    pub limits: Limits,
    /// The pipeline's frame size.
    pub size: FrameSize,
    /// Frames the virtual camera's ring keeps for the observer.
    pub ring: usize,
    /// The size the capture is opened at.
    pub capture_size: FrameSize,
    /// Reads the calling thread's allocation count (the allocation test).
    pub counter: Option<fn() -> u64>,
    /// The clock panics when it reads this time or later.
    pub clock_panics_at: Option<u64>,
    /// While `true`, the clock panics when the inference thread reads it,
    /// which it does only for a capture error: outside that thread's panic
    /// boundary, so the thread ends.
    pub inference_clock_panics: Arc<AtomicBool>,
    /// With `On`, the harness holds the reader and wants pictures from the
    /// start.
    pub preview: Preview,
    /// Receives `("output", class)` from the camera factory on the output
    /// thread, and `("inference", class)` from the detector factory's first
    /// build on the inference thread. Read by [`Setup::start`] and its
    /// `start_with_*` siblings only, not by [`Setup::start_loop`].
    pub thread_report: Option<mpsc::Sender<(&'static str, ThreadClass)>>,
    /// The scripted landmarker's step per frame number.
    pub landmarks: Script<LandmarkStep>,
    /// Build `k` (from 0) of the landmarker fails with this, if any.
    pub landmarker_builds: Script<Option<StageError>>,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            detect: script(|_| one(face_a())),
            cover: script(|_| CoverStep::Draw),
            landmarks: script(|_| LandmarkStep::Present),
            landmarker_builds: script(|_| None),
            detector_builds: script(|_| None),
            cover_builds: script(|_| None),
            camera_fails: None,
            camera: Box::new(|_| {}),
            settings: settings(FaceLostSetting::StrongBlur),
            limits: PACED,
            size: size(),
            ring: 64,
            capture_size: size(),
            counter: None,
            clock_panics_at: None,
            inference_clock_panics: Arc::new(AtomicBool::new(false)),
            preview: Preview::Off,
            thread_report: None,
        }
    }
}

pub struct Harness {
    pub capture: Option<CaptureCamera>,
    pub pipeline: Option<Pipeline>,
    pub observer: SentObserver,
    pub detector: Arc<Probe>,
    pub cover: Arc<Probe>,
    /// The scripted landmarker's own probe.
    pub landmarker: Arc<Probe>,
    /// The preview's reader, wanting pictures, for `Preview::On`.
    pub preview: Option<PreviewReader>,
    size: FrameSize,
    clock: Arc<AtomicU64>,
    /// Records read so far.
    cursor: u64,
}

impl Setup {
    pub fn start(self) -> Harness {
        let detector = Probe::new(self.counter);
        let make_detector = detector_factory(
            &detector,
            Arc::clone(&self.detect),
            Arc::clone(&self.detector_builds),
        );
        let cover = Probe::new(self.counter);
        let make_cover = cover_factory(
            &cover,
            Arc::clone(&self.cover),
            Arc::clone(&self.cover_builds),
            self.size,
        );
        let landmarker = self.scripted_landmarker();
        self.launch(detector, make_detector, landmarker, cover, make_cover)
    }

    /// Starts with `make_landmarker` in place of the scripted landmarker;
    /// its script, its build script and `Harness::landmarker` go unused.
    pub fn start_with_landmarker<L: Landmarks + 'static>(
        self,
        make_landmarker: impl FnMut() -> Result<L, StageError> + Send + 'static,
    ) -> Harness {
        let detector = Probe::new(self.counter);
        let make_detector = detector_factory(
            &detector,
            Arc::clone(&self.detect),
            Arc::clone(&self.detector_builds),
        );
        let cover = Probe::new(self.counter);
        let make_cover = cover_factory(
            &cover,
            Arc::clone(&self.cover),
            Arc::clone(&self.cover_builds),
            self.size,
        );
        let landmarker = (Probe::new(self.counter), make_landmarker);
        self.launch(detector, make_detector, landmarker, cover, make_cover)
    }

    /// The scripted landmarker's probe and factory.
    fn scripted_landmarker(
        &self,
    ) -> (
        Arc<Probe>,
        impl FnMut() -> Result<ScriptedLandmarker, StageError> + Send + use<>,
    ) {
        let probe = Probe::new(self.counter);
        let make = landmarker_factory(
            &probe,
            Arc::clone(&self.landmarks),
            Arc::clone(&self.landmarker_builds),
        );
        (probe, make)
    }

    /// Starts with `make_cover` in place of the scripted cover; the cover
    /// script, its build script and `Harness::cover` go unused.
    pub fn start_with_cover<C: Cover + 'static>(
        self,
        make_cover: impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
    ) -> Harness {
        let detector = Probe::new(self.counter);
        let make_detector = detector_factory(
            &detector,
            Arc::clone(&self.detect),
            Arc::clone(&self.detector_builds),
        );
        let cover = Probe::new(self.counter);
        let landmarker = self.scripted_landmarker();
        self.launch(detector, make_detector, landmarker, cover, make_cover)
    }

    /// Starts with `make_detector` in place of the scripted detector; the
    /// detector script, its build script and `Harness::detector` go unused.
    pub fn start_with_detector<D: Detect + 'static>(
        self,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
    ) -> Harness {
        let detector = Probe::new(self.counter);
        let cover = Probe::new(self.counter);
        let make_cover = cover_factory(
            &cover,
            Arc::clone(&self.cover),
            Arc::clone(&self.cover_builds),
            self.size,
        );
        let landmarker = self.scripted_landmarker();
        self.launch(detector, make_detector, landmarker, cover, make_cover)
    }

    /// Starts with both `make_detector` and `make_cover` in place of the
    /// scripted stages; their scripts, build scripts and probes go unused.
    pub fn start_with<D: Detect + 'static, C: Cover + 'static>(
        self,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
        make_cover: impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
    ) -> Harness {
        let detector = Probe::new(self.counter);
        let cover = Probe::new(self.counter);
        let landmarker = self.scripted_landmarker();
        self.launch(detector, make_detector, landmarker, cover, make_cover)
    }

    fn launch<D: Detect + 'static, L: Landmarks + 'static, C: Cover + 'static>(
        self,
        detector: Arc<Probe>,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
        (landmarker, make_landmarker): (
            Arc<Probe>,
            impl FnMut() -> Result<L, StageError> + Send + 'static,
        ),
        cover: Arc<Probe>,
        make_cover: impl FnMut(RenderSettings) -> Result<C, StageError> + Send + 'static,
    ) -> Harness {
        let capture = FakeCapture::new();
        let (camera, mut receivers) =
            open_fake(&capture, self.capture_size, NonZeroU8::MIN).unwrap();
        let mut virtual_camera = VirtualCamera::new(self.size).unwrap().with_ring(self.ring);
        (self.camera)(&mut virtual_camera);
        let observer = virtual_camera.observer();
        let (clock, read_clock) = scripted_clock(self.clock_panics_at, self.inference_clock_panics);
        let output_report = self.thread_report.clone();
        let mut inference_report = self.thread_report;
        let mut make_detector = make_detector;
        let make_detector = move || {
            if let Some(report) = inference_report.take() {
                let _ = report.send(("inference", platform::current_thread_class()));
            }
            make_detector()
        };
        let make_camera = camera_factory(self.camera_fails, virtual_camera);
        let make_camera = move || {
            if let Some(report) = output_report {
                let _ = report.send(("output", platform::current_thread_class()));
            }
            make_camera()
        };
        let mut pipeline = Pipeline::start(
            receivers.remove(0),
            self.size,
            make_camera,
            make_detector,
            make_landmarker,
            make_cover,
            self.settings,
            self.limits,
            PolicyConfig::default(),
            read_clock,
            self.preview,
        )
        .unwrap();
        let preview = pipeline.take_preview();
        if let Some(reader) = &preview {
            reader.want(true);
        }
        Harness {
            capture: Some(camera),
            pipeline: Some(pipeline),
            observer,
            detector,
            cover,
            landmarker,
            preview,
            size: self.size,
            clock,
            cursor: 0,
        }
    }
}

/// The test's clock and the pipeline's reading of it, which panics at
/// `panics_at` or later, and on the inference thread while
/// `inference_panics` is set.
fn scripted_clock(
    panics_at: Option<u64>,
    inference_panics: Arc<AtomicBool>,
) -> (Arc<AtomicU64>, Clock) {
    let clock = Arc::new(AtomicU64::new(0));
    let reading = Arc::clone(&clock);
    let poison = panics_at.unwrap_or(u64::MAX);
    let read_clock: Clock = Arc::new(move || {
        let now = reading.load(Ordering::SeqCst);
        assert!(now < poison, "scripted clock panic");
        let inference = std::thread::current().name() == Some("garim-inference");
        assert!(
            !(inference && inference_panics.load(Ordering::SeqCst)),
            "scripted clock panic on the inference thread"
        );
        at(now)
    });
    (clock, read_clock)
}

/// What a virtual camera made inside `make_camera` hands back once it
/// exists: its signals and its observer.
pub type Made = Arc<OnceLock<(Signals, SentObserver)>>;

/// The test's ends of a loop started with [`Setup::start_loop`], whose
/// pipeline belongs to someone else (the keeper).
pub struct Feed {
    capture: CaptureCloser,
    /// Set on the output thread once the virtual camera was made.
    pub made: Made,
    pub detector: Arc<Probe>,
    pub cover: Arc<Probe>,
    clock: Arc<AtomicU64>,
}

impl Feed {
    /// Delivers frame `n`, captured at `millis`, at the default size.
    pub fn deliver(&mut self, n: u32, millis: u64) {
        self.deliver_from(n, millis, size());
    }

    /// Delivers frame `n` from a picture of `source` size (another size
    /// than the loop's starts a new capture generation).
    pub fn deliver_from(&mut self, n: u32, millis: u64, source: FrameSize) {
        self.clock.fetch_max(millis, Ordering::SeqCst);
        let picture = picture(n, source);
        self.capture
            .lock()
            .as_mut()
            .expect("the capture was closed")
            .deliver(&picture.picture(), at(millis));
    }

    /// Delivers [`moving_picture`]`(n)`, captured at `millis`; `false`
    /// once the capture was closed (the loop stopped), so a feeder can
    /// wait for the next loop instead of failing.
    pub fn deliver_moving(&mut self, n: u32, millis: u64) -> bool {
        self.clock.fetch_max(millis, Ordering::SeqCst);
        let picture = moving_picture(n);
        let mut capture = self.capture.lock();
        let Some(camera) = capture.as_mut() else {
            return false;
        };
        camera.deliver(&picture.picture(), at(millis));
        true
    }

    /// Makes the capture report `error`, as a camera that fails or goes
    /// away mid-stream does.
    pub fn fail(&mut self, error: StageError) {
        self.capture
            .lock()
            .as_mut()
            .expect("the capture was closed")
            .fail(error);
    }

    /// A handle that closes this loop's capture from elsewhere (the source).
    pub fn closer(&self) -> CaptureCloser {
        self.capture.clone()
    }

    /// The virtual camera's observer; the camera must have been made.
    pub fn observer(&self) -> SentObserver {
        self.made
            .get()
            .expect("the camera was not made yet")
            .1
            .clone()
    }

    /// Releases every hold and closes the capture, so the loop's threads
    /// can end.
    pub fn close(&mut self) {
        self.detector.release_all();
        self.cover.release_all();
        self.capture.close();
    }
}

/// Closes a loop's fake capture camera, as a source releases the camera.
#[derive(Clone)]
pub struct CaptureCloser(Arc<Mutex<Option<CaptureCamera>>>);

impl CaptureCloser {
    fn lock(&self) -> MutexGuard<'_, Option<CaptureCamera>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A fake capture camera opened with no loop reading it, as a source
    /// holds one before its loop exists.
    pub fn opened() -> CaptureCloser {
        let capture = FakeCapture::new();
        let (camera, _receivers) = open_fake(&capture, size(), NonZeroU8::MIN).unwrap();
        CaptureCloser(Arc::new(Mutex::new(Some(camera))))
    }

    /// Closes the capture; its receiver reports the camera closed. The
    /// camera is dropped after the lock.
    pub fn close(&self) {
        let camera = self.lock().take();
        drop(camera);
    }

    pub fn is_closed(&self) -> bool {
        self.lock().is_none()
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        self.close();
    }
}

/// A gate a scripted step waits at until the test opens it.
#[derive(Clone, Default)]
pub struct Gate {
    state: Arc<(Mutex<(bool, u64)>, Condvar)>,
}

impl Gate {
    fn lock(&self) -> MutexGuard<'_, (bool, u64)> {
        self.state.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Blocks until the gate is open.
    pub fn wait(&self) {
        let mut state = self.lock();
        state.1 += 1;
        self.state.1.notify_all();
        let (guard, wait) = self
            .state
            .1
            .wait_timeout_while(state, GUARD, |state| !state.0)
            .unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        assert!(!wait.timed_out(), "a gate was never opened");
    }

    /// Waits until something waits at the gate.
    pub fn wait_entered(&self) {
        let state = self.lock();
        let (guard, wait) = self
            .state
            .1
            .wait_timeout_while(state, GUARD, |state| state.1 == 0)
            .unwrap_or_else(PoisonError::into_inner);
        drop(guard);
        assert!(!wait.timed_out(), "nothing reached the gate");
    }

    pub fn open(&self) {
        self.lock().0 = true;
        self.state.1.notify_all();
    }
}

impl Setup {
    /// Starts a loop with the preview on as a real source does: the
    /// virtual camera is made inside `make_camera`, on the output thread,
    /// where `camera` scripts it; only then do its signals and observer go
    /// into [`Feed::made`]. The preview's reader stays in the pipeline.
    pub fn start_loop(self) -> Result<(Pipeline, Feed), StageError> {
        let detector = Probe::new(None);
        let make_detector = detector_factory(
            &detector,
            Arc::clone(&self.detect),
            Arc::clone(&self.detector_builds),
        );
        let cover = Probe::new(None);
        let make_cover = cover_factory(
            &cover,
            Arc::clone(&self.cover),
            Arc::clone(&self.cover_builds),
            self.size,
        );
        // The keeper's loops run with the hold off, so this is not built.
        let (_, make_landmarker) = self.scripted_landmarker();
        let capture = FakeCapture::new();
        let (camera, mut receivers) =
            open_fake(&capture, self.capture_size, NonZeroU8::MIN).unwrap();
        let made: Made = Arc::default();
        let slot = Arc::clone(&made);
        let (size, ring, fails, script) = (self.size, self.ring, self.camera_fails, self.camera);
        let make_camera = move || {
            if let Some(error) = fails {
                return Err(error);
            }
            let mut virtual_camera = VirtualCamera::new(size).unwrap().with_ring(ring);
            script(&mut virtual_camera);
            let _ = slot.set((virtual_camera.signals(), virtual_camera.observer()));
            Ok(virtual_camera)
        };
        let (clock, read_clock) = scripted_clock(self.clock_panics_at, self.inference_clock_panics);
        let pipeline = Pipeline::start(
            receivers.remove(0),
            self.size,
            make_camera,
            make_detector,
            make_landmarker,
            make_cover,
            self.settings,
            self.limits,
            PolicyConfig::default(),
            read_clock,
            Preview::On,
        )?;
        let feed = Feed {
            capture: CaptureCloser(Arc::new(Mutex::new(Some(camera)))),
            made,
            detector,
            cover,
            clock,
        };
        Ok((pipeline, feed))
    }
}

/// A loop source that starts loop `k` (from 0) from `setups(k)` with the
/// settings the keeper passes, as a real source does through
/// [`Setup::start_loop`], and hands each loop's feed to the test. Its camera
/// handle closes the loop's fake capture when the keeper drops it; its
/// signals read the virtual camera once it was made, and keep the loop
/// while it reports at least one reader.
pub struct FeedSource {
    pub setups: Arc<dyn Fn(u64) -> Setup + Send + Sync>,
    pub feeds: mpsc::Sender<Feed>,
    pub started: u64,
}

impl LoopSource for FeedSource {
    fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
        let setup = Setup {
            settings,
            ..(self.setups)(self.started)
        };
        self.started += 1;
        let (pipeline, feed) = setup.start_loop()?;
        let signals = Arc::new(MadeSignals(Arc::clone(&feed.made)));
        let camera = Box::new(ClosesOnDrop(feed.closer()));
        let _ = self.feeds.send(feed);
        Ok(Started {
            pipeline,
            signals,
            camera,
            reopen: None,
            reopening: None,
        })
    }
}

struct MadeSignals(Made);

impl LoopSignals for MadeSignals {
    fn readers(&self) -> ReaderCount {
        self.0
            .get()
            .map_or(ReaderCount::Unknown, |(signals, _)| signals.readers())
    }

    fn session(&self) -> SessionState {
        self.0
            .get()
            .map_or(SessionState::NotStarted, |(signals, _)| signals.session())
    }

    fn keeps_loop(&self) -> bool {
        matches!(self.readers(), ReaderCount::Known(count) if count > 0)
    }
}

struct ClosesOnDrop(CaptureCloser);

impl Drop for ClosesOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

fn camera_factory(
    fails: Option<StageError>,
    camera: VirtualCamera,
) -> impl FnOnce() -> Result<VirtualCamera, StageError> + Send + 'static {
    move || match fails {
        Some(error) => Err(error),
        None => Ok(camera),
    }
}

fn detector_factory(
    probe: &Arc<Probe>,
    script: Script<Step>,
    builds: Script<Option<StageError>>,
) -> impl FnMut() -> Result<ScriptedDetector, StageError> + Send + 'static {
    let probe = Arc::clone(probe);
    move || {
        let mut build = 0;
        probe.change(|state| {
            build = state.builds;
            state.builds += 1;
        });
        if let Some(error) = builds(u32::try_from(build).unwrap()) {
            return Err(error);
        }
        probe.change(|state| state.alive += 1);
        Ok(ScriptedDetector {
            script: Arc::clone(&script),
            probe: Arc::clone(&probe),
            out: Vec::with_capacity(4),
        })
    }
}

fn landmarker_factory(
    probe: &Arc<Probe>,
    script: Script<LandmarkStep>,
    builds: Script<Option<StageError>>,
) -> impl FnMut() -> Result<ScriptedLandmarker, StageError> + Send + use<> {
    let probe = Arc::clone(probe);
    move || {
        let mut build = 0;
        probe.change(|state| {
            build = state.builds;
            state.builds += 1;
        });
        if let Some(error) = builds(u32::try_from(build).unwrap()) {
            return Err(error);
        }
        probe.change(|state| state.alive += 1);
        Ok(ScriptedLandmarker {
            script: Arc::clone(&script),
            probe: Arc::clone(&probe),
            current: None,
        })
    }
}

fn cover_factory(
    probe: &Arc<Probe>,
    script: Script<CoverStep>,
    builds: Script<Option<StageError>>,
    size: FrameSize,
) -> impl FnMut(RenderSettings) -> Result<ScriptedCover, StageError> + Send + 'static {
    let probe = Arc::clone(probe);
    move |render| {
        let mut build = 0;
        probe.change(|state| {
            build = state.builds;
            state.builds += 1;
        });
        if let Some(error) = builds(u32::try_from(build).unwrap()) {
            return Err(error);
        }
        probe.change(|state| state.alive += 1);
        Ok(ScriptedCover {
            inner: FrameCover::new(size, render, artwork())?,
            script: Arc::clone(&script),
            probe: Arc::clone(&probe),
        })
    }
}

impl Harness {
    pub fn pipeline(&self) -> &Pipeline {
        self.pipeline.as_ref().unwrap()
    }

    pub fn status_now(&self) -> Status {
        self.pipeline().status()
    }

    pub fn wait_status(&self, until: impl FnMut(&Status) -> bool) -> Status {
        self.pipeline()
            .wait_for_status(until, GUARD, 400)
            .ok_or_else(|| self.status_now())
            .expect("the status never got there")
    }

    pub fn set_clock(&self, millis: u64) {
        self.clock.fetch_max(millis, Ordering::SeqCst);
    }

    /// Delivers frame `n`, captured at `millis`, at the pipeline's size.
    pub fn deliver(&mut self, n: u32, millis: u64) {
        self.deliver_from(n, millis, self.size);
    }

    /// Delivers frame `n` from a picture of `source` size (another size
    /// starts a new capture generation).
    pub fn deliver_from(&mut self, n: u32, millis: u64, source: FrameSize) {
        self.set_clock(millis);
        self.deliver_ahead_of_clock(n, millis, source);
    }

    /// Delivers frame `n` captured at `millis` without moving the clock,
    /// which may then read earlier than the capture.
    pub fn deliver_ahead_of_clock(&mut self, n: u32, millis: u64, source: FrameSize) {
        let picture = picture(n, source);
        self.capture
            .as_mut()
            .unwrap()
            .deliver(&picture.picture(), at(millis));
    }

    pub fn fail(&mut self, error: StageError) {
        self.capture.as_mut().unwrap().fail(error);
    }

    /// The next sent frame, waiting for it.
    pub fn next(&mut self) -> Sent {
        self.observer.wait_for(self.cursor + 1, GUARD).unwrap();
        let sent = self.observer.record(self.cursor).unwrap();
        self.cursor += 1;
        sent
    }

    /// Delivers frame `n` and returns the next sent frame.
    pub fn send(&mut self, n: u32, millis: u64) -> Sent {
        self.deliver(n, millis);
        self.next()
    }

    /// The first sent frame from here on that satisfies `wanted`, skipping
    /// at most 40 others (watchdog and capture-timeout frames).
    pub fn next_matching(&mut self, wanted: impl Fn(&Sent) -> bool) -> Sent {
        for _ in 0..40 {
            let sent = self.next();
            if wanted(&sent) {
                return sent;
            }
        }
        panic!("no sent frame matched");
    }

    /// The next sent frame, waiting for it, and whether the transport sent
    /// it again rather than a frame composed for it.
    pub fn next_resent(&mut self) -> (Sent, bool) {
        let sent = self.next();
        let resent = self.observer.was_resent(self.cursor - 1).unwrap();
        (sent, resent)
    }

    /// The first sent frame from here on that was composed for its send,
    /// skipping at most 40 that were sent again.
    pub fn next_composed(&mut self) -> Sent {
        for _ in 0..40 {
            let (sent, resent) = self.next_resent();
            if !resent {
                return sent;
            }
        }
        panic!("only frames sent again");
    }

    /// Skips every frame sent so far.
    pub fn skip_sent(&mut self) {
        self.cursor = self.observer.sent();
    }

    /// The newest preview picture since the last call, if any.
    pub fn take_preview(&mut self) -> Option<&PreviewImage> {
        self.preview.as_mut().unwrap().take()
    }

    /// Closes the capture, then stops the pipeline. Releases every hold
    /// first, so a failed test cannot leave a thread blocked.
    pub fn finish(&mut self) {
        self.detector.release_all();
        self.cover.release_all();
        self.landmarker.release_all();
        drop(self.capture.take());
        if let Some(pipeline) = self.pipeline.take() {
            pipeline.stop();
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.finish();
    }
}
