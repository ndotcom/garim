// SPDX-License-Identifier: GPL-3.0-or-later
//! The harness the pipeline tests share: a fake capture camera, a scripted
//! detector, a scripted cover over the real `FrameCover`, and the fake
//! virtual camera with its observer.
//!
//! Frames are synthetic: a one-pixel checkerboard of two marker colours,
//! with the frame number in the top-left pixel. A face box is "bare" where
//! an output pixel equals the camera pixel at that position: a fill, a
//! mosaic or a blur of the checkerboard (every block holds both colours)
//! and the neutral frame never do. The scripts
//! read the frame number from the frame itself, so a frame skipped by the
//! newest-wins hand-offs cannot shift the script.
//!
//! Pacing (no sleep, no clock): deliver one frame, wait on the observer
//! until one more frame was sent, assert, deliver the next. The guard of
//! every wait of the test thread only fails a test that would otherwise
//! hang. Neither a scripted stage's `Probe` hold nor a scripted step's wait
//! at a `Gate` has a guard: each lasts until the test releases or opens it.

use std::num::NonZeroU8;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, mpsc};
use std::time::Duration;

use garim_app::keeper::{LoopSignals, LoopSource, Started};
use garim_app::pipeline::{
    Clock, Detect, Landmarks, Limits, MaskGate, MaskReady, Pipeline, Preparing, Preview,
    PreviewImage, PreviewReader, Readiness, Segment, SegmenterChoice, SegmenterSide, Settings,
    Status,
};
use garim_app::platform::{self, ThreadClass};
use garim_capture::fake::{
    FakeCamera as CaptureCamera, FakeCapture, FakePicture, Layout, open_fake,
};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverMargin, CoverStyle, Covering, FaceLandmarks,
    FaceLostSetting, FaceTrack, Frame, FrameMut, FrameSize, LandmarkPoint, MESH_POINTS, MeshPoint,
    Observation, PixelRect, PolicyConfig, PolicyOutput, Recovery, RegionDraw, Slot, Stage,
    StageError,
};
use garim_render::{
    Artwork, BackgroundEffect, Bgr, CoverArtwork, CoverPicture, EmojiChoice, FittedPicture,
    FrameCover, MaskKind, MosaicSize, RenderSettings,
};
use garim_vcam::fake::{FakeCamera as VirtualCamera, FakeDriver, Sent, SentObserver};
use garim_vcam::{ReaderCount, SessionState, Signals, VirtualCamera as _};
use garim_vision::hooks::{FaceSpec, eye_distances, plausible_face};
use garim_vision::{Detection, LandmarkCrop, SegmenterKind};

/// Bounds every wait of the test thread; reaching it fails the test.
/// Neither a `Probe` hold nor a scripted step's wait at a `Gate` is bounded
/// by it; see `Probe::hold` and `Gate::wait`.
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
/// 크게's (and 잘게's) mosaic of [`face_a`]'s region (52, 26, 20, 20): every block
/// is half of each checkerboard colour, so their rounded mean.
pub const CHECKER_MEAN: Bgr = Bgr {
    blue: 60,
    green: 51,
    red: 43,
};

/// Non-watchdog tests: no watchdog frame can come within the guard.
pub const PACED: Limits = Limits {
    capture_timeout: Duration::from_secs(30),
    output_limit: Duration::from_secs(60),
};

/// Watchdog tests: neutral frames come by themselves. Under these limits
/// the loop also times out for real every 50 ms while no frame comes, and
/// a timeout's pair can replace a wanted pair still waiting for the output
/// thread; a test that does not want those frames asks for
/// [`FrameWait::Quiet`].
pub const WATCHDOG: Limits = Limits {
    capture_timeout: Duration::from_millis(50),
    output_limit: Duration::from_millis(100),
};

/// How long the loop really waits for each camera frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FrameWait {
    /// As the product: the capture timeout, through `Pipeline::start`
    /// itself.
    #[default]
    Real,
    /// [`QUIET_WAIT`]: no capture timeout comes unless the test publishes
    /// one (`Harness::fail`). Read by [`Setup::start`] and its
    /// `start_with_*` siblings only.
    Quiet,
}

/// The wait of [`FrameWait::Quiet`]: `PACED`'s capture timeout, six times
/// the guard. A test ends promptly all the same, since the harness closes
/// the capture, which wakes the wait, before it stops the pipeline.
pub const QUIET_WAIT: Duration = Duration::from_secs(30);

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
        style: CoverStyle::Mosaic,
        colour,
        mosaic: MosaicSize::Medium,
        emoji: EmojiChoice::default(),
        keep_covered: false,
        mask_hold: false,
        background: BackgroundEffect::None,
        picture: None,
        mask_kind: garim_render::MaskKind::Dental,
    }
}

/// A 1x1 opaque grey as mask and every emoji: the harness's default,
/// 모자이크, draws no artwork; a test that sets 마스크 or 이모지 draws this
/// grey.
pub fn artwork() -> CoverArtwork {
    let picture = Arc::new(Artwork::new(1, vec![0x80, 0x80, 0x80, 0xFF]).unwrap());
    CoverArtwork {
        mask: Arc::clone(&picture),
        emoji: std::array::from_fn(|_| Arc::clone(&picture)),
        own: None,
        whole_frame: None,
    }
}

/// [`artwork`] with, given a colour, a whole-frame picture of that one
/// BGRA colour fitted to `size`: the picture background's backdrop.
pub fn artwork_for(size: FrameSize, whole_frame: Option<[u8; 4]>) -> CoverArtwork {
    let mut artwork = artwork();
    artwork.whole_frame = whole_frame.map(|colour| {
        let picture = CoverPicture::new(1, 1, Arc::from(colour.as_slice())).unwrap();
        FittedPicture::fit(&picture, size).unwrap()
    });
    artwork
}

/// Whether every pixel of `sent` is `colour`: the picture alone.
pub fn picture_alone(sent: &Sent, colour: [u8; 4]) -> bool {
    sent.bytes.as_chunks::<4>().0.iter().all(|p| *p == colour)
}

/// Whether no pixel of `sent` is frame `n`'s camera pixel: the whole frame
/// blurred (a blur of the checkerboard never equals it), and not neutral.
pub fn whole_blur(sent: &Sent, n: u32) -> bool {
    let frame = PixelRect {
        x: 0,
        y: 0,
        width: WIDTH,
        height: HEIGHT,
    };
    !is_neutral(sent) && bare_pixels(sent, n, frame) == 0
}

/// The picture background's one colour as a BGRA pixel, told apart from
/// the cover's: the whole-frame picture of the background tests.
pub const PICTURE_PIXEL: [u8; 4] = [0x30, 0x90, 0x50, 0xFF];

/// The frame drawn as having no matte, under the cover policy's own
/// decision (`Covered` or `Holding`: a fault of the background model never
/// changes it): under the picture the picture alone; under the blur the
/// whole frame blurred with face A covered. The policy is what tells the
/// picture alone from a whole-frame cover of the same picture, and the
/// blur from a solid frame.
pub fn no_matte_output(sent: &Sent, n: u32, background: BackgroundEffect) -> bool {
    let covering = matches!(sent.policy, PolicyOutput::Covered | PolicyOutput::Holding);
    covering
        && match background {
            BackgroundEffect::Picture => picture_alone(sent, PICTURE_PIXEL),
            _ => whole_blur(sent, n) && face_covered(sent) && !one_colour_beside_the_cover(sent),
        }
}

/// The harness's emoji artwork's colour ([`artwork`], an opaque 1x1 grey
/// drawn untinted), which is also the neutral frame's colour.
pub const ARTWORK_GREY: Bgr = Bgr {
    blue: 0x80,
    green: 0x80,
    red: 0x80,
};

/// Face A's cover region under the harness's `Generous` margin: the box
/// (56, 30, 12) grown by 0.3 of its size on each side, edges rounded
/// outward. The emoji's square is centred on it with its longer side, so
/// it is exactly this square.
pub const FACE_A_REGION: PixelRect = PixelRect {
    x: 52,
    y: 26,
    width: 20,
    height: 20,
};

/// Whether every pixel of `sent` outside [`FACE_A_REGION`] is one and the
/// same colour: a solid frame with the cover over it. A blur of the
/// camera's checkerboard, whose first pixel carries the frame number, is
/// not one colour.
pub fn one_colour_beside_the_cover(sent: &Sent) -> bool {
    let region = FACE_A_REGION;
    let inside = |i: usize| {
        let (x, y) = ((i as u32 % WIDTH) as i32, (i as u32 / WIDTH) as i32);
        (region.x..region.x + region.width as i32).contains(&x)
            && (region.y..region.y + region.height as i32).contains(&y)
    };
    let mut rest = sent
        .bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(i, _)| !inside(*i))
        .map(|(_, p)| p);
    let first = rest.next();
    rest.all(|p| Some(p) == first)
}

/// Whether face A is covered as 이모지 draws it under the harness (the one
/// place the background tests say what a covered face looks like): its
/// whole cover region is the artwork's grey. That grey is the neutral
/// frame's colour, so the neutral frame is ruled out here too.
pub fn face_covered(sent: &Sent) -> bool {
    !is_neutral(sent) && filled(sent, FACE_A_REGION, ARTWORK_GREY)
}

/// The limits of the hung-matte test: a short frame wait, so a stop that
/// leaves a hung matte thread waits twice it, not a minute.
pub const SHORT_WAIT: Limits = Limits {
    capture_timeout: Duration::from_millis(200),
    output_limit: Duration::from_secs(60),
};

pub fn settings(face_lost: FaceLostSetting) -> Settings {
    Settings {
        face_lost,
        margin: CoverMargin::Generous,
        render: render(COLOUR),
        covering: Covering::On,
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

/// Whether `sent` shows `track`'s face MASKED in frame `n`: policy
/// `Covered` or `Holding`, no fallback, the frame number `n`, and at the
/// detector's nose point and two mouth corners of `track` (those three
/// pixels alone, what the product's trust test vouches for) the sent pixel
/// is not the camera's. The rest of the face's box may show the picture:
/// the eyes stay visible under the health mask by design. A blurred face
/// is checked with `covered` (no camera pixel in the whole box) instead.
pub fn masked(sent: &Sent, n: u32, track: &FaceTrack) -> bool {
    let Observation::Detected(five) = track.observation() else {
        return false;
    };
    let shows_camera = |point: LandmarkPoint| {
        let (Ok(x), Ok(y)) = (u32::try_from(point.x), u32::try_from(point.y)) else {
            return true;
        };
        x >= WIDTH || y >= HEIGHT || pixel(sent, x, y) == camera_pixel(n, x, y)
    };
    let points = [five.nose_tip, five.mouth_left, five.mouth_right];
    matches!(
        sent.policy,
        garim_core::PolicyOutput::Covered | garim_core::PolicyOutput::Holding
    ) && sent.fallback.is_none()
        && frame_number(&sent.bytes) == Some(n)
        && !points.into_iter().any(shows_camera)
}

/// The detector's nose point and two mouth corners of `track`, the pixels
/// [`masked`] checks.
pub fn trusted_points(track: &FaceTrack) -> [LandmarkPoint; 3] {
    let Observation::Detected(five) = track.observation() else {
        panic!("a generated track is detected");
    };
    [five.nose_tip, five.mouth_left, five.mouth_right]
}

/// The pixel of `sent` at `point`.
pub fn pixel_at(sent: &Sent, point: LandmarkPoint) -> [u8; 4] {
    pixel(sent, point.x as u32, point.y as u32)
}

/// Frame `n` as the camera delivers it at the default size, every pixel
/// `value` in its three colour bytes except the top-left one, which keeps
/// the frame number (so the scripts read it as [`picture`]'s).
pub fn solid_picture(n: u32, value: u8) -> FakePicture {
    FakePicture::from_fn(Layout::Bgra, size(), move |_, row, column| {
        let (x, channel) = (column as u32 / 4, column % 4);
        if (x, row as u32) == (0, 0) {
            return camera_pixel(n, 0, 0)[channel];
        }
        if channel == 3 { 0xFF } else { value }
    })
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
    /// Return these detections as they are (a generated face's box, score
    /// and five points).
    Detected([Option<Detection>; 2]),
    /// Wait until released, then return these detections as they are.
    HoldDetected([Option<Detection>; 2]),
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
    /// Copy the camera picture into the output, then return this error
    /// without drawing: raw pixels are already in the output when the error
    /// comes back, the worst case for the rule that an error sends the
    /// neutral frame.
    CopyThenFail(StageError),
    /// Draw, then say that a `Mask` region was drawn as its blur
    /// (`CoverInput::blurred_instead_of_mask`), whatever was drawn.
    BlursMask,
}

/// Copies every row of the camera picture `frame` into `out`.
pub fn copy_camera_rows(frame: &Frame<'_>, out: &mut FrameMut<'_>) {
    for y in 0..frame.size().height() {
        if let (Some(from), Some(to)) = (frame.row(y), out.row_mut(y)) {
            let len = from.len().min(to.len());
            to[..len].copy_from_slice(&from[..len]);
        }
    }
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
    /// The frame number of a scripted landmarker's last run, stored before
    /// the run: what a [`ScriptedGate`] called after it reads.
    current: AtomicU32,
    /// Per frame number, whether the plan a scripted cover was handed asked
    /// to stand.
    stands: [AtomicBool; 64],
    /// Per frame number, each region's draw choice in the plan a scripted
    /// cover was handed ([`draw_code`]; 0: no region).
    draws: [[AtomicU8; 4]; 64],
    /// Per frame number, the track of the first region of the plan a
    /// scripted cover was handed, plus one (0: no region or no track).
    tracks: [AtomicU64; 64],
    /// The calls of a scripted cover's `forget_mask_poses`.
    forgets: AtomicU64,
    /// Per frame number, the rectangle of the first region of the plan a
    /// scripted cover was handed: x, y, width and height, 16 bits each
    /// (0: no region; a region is never empty).
    rects: [AtomicU64; 64],
    /// Per frame number, the bits of the mask light (`f32::to_bits`) a
    /// scripted cover read through `CoverInput::mask_light` (0: 0.0, also
    /// for a frame no cover was handed).
    lights: [AtomicU32; 64],
    /// Per build of the scripted cover's factory (the first 16), the mask
    /// kind of the render settings it was asked for ([`kind_code`]; 0:
    /// no such build).
    built_kinds: [AtomicU8; 16],
    /// Per build of the scripted segmenter's factory (the first 16), the
    /// kind it built ([`segmenter_code`]; 0: no such build).
    segmenter_kinds: [AtomicU8; 16],
    /// Builds of the scripted preparation made on a thread other than the
    /// loop's worker (`garim-matte-prepare`): zero in every product run.
    pub off_worker: AtomicU64,
}

/// A segmenter kind as one byte for [`Probe::segmenter_kinds`]; 0 is none.
fn segmenter_code(kind: SegmenterKind) -> u8 {
    match kind {
        SegmenterKind::Landscape => 1,
        SegmenterKind::Multiclass => 2,
    }
}

/// A mask kind as one byte for [`Probe::built_kinds`] and the stamp of
/// [`Setup::stamp_kind`]; 0 is none.
fn kind_code(kind: MaskKind) -> u8 {
    match kind {
        MaskKind::Dental => 1,
        MaskKind::ThreePanel => 2,
    }
}

fn kind_of(code: u8) -> Option<MaskKind> {
    match code {
        1 => Some(MaskKind::Dental),
        2 => Some(MaskKind::ThreePanel),
        _ => None,
    }
}

/// The two bytes after the kind's code in the stamp of
/// [`Setup::stamp_kind`]: no camera pixel and no neutral frame has them.
const STAMP: [u8; 2] = [0x5A, 0xA5];

/// The mask kind of the cover that drew `sent`, from the stamp a cover
/// started under [`Setup::stamp_kind`] writes at pixel (1, 0); `None`
/// without one.
pub fn stamped_kind(sent: &Sent) -> Option<MaskKind> {
    match sent.bytes.get(4..8)? {
        [code, a, b, 0xFF] if [*a, *b] == STAMP => kind_of(*code),
        _ => None,
    }
}

/// A draw choice as one byte for [`Probe::draws`]; 0 is no region.
fn draw_code(draw: RegionDraw) -> u8 {
    match draw {
        RegionDraw::AsStyle => 1,
        RegionDraw::Blur => 2,
        RegionDraw::Mask(Slot::First) => 3,
        RegionDraw::Mask(Slot::Second) => 4,
    }
}

fn draw_of(code: u8) -> Option<RegionDraw> {
    match code {
        1 => Some(RegionDraw::AsStyle),
        2 => Some(RegionDraw::Blur),
        3 => Some(RegionDraw::Mask(Slot::First)),
        4 => Some(RegionDraw::Mask(Slot::Second)),
        _ => None,
    }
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
    /// The matte thread's factory's finished builds (a prepared segmenter
    /// is not counted).
    built: u64,
    alive: u64,
    holds: u64,
    releases: u64,
    /// The frame number of the first scripted segmenter run that was
    /// held, recorded before that frame counts as seen.
    held_frame: Option<u32>,
    /// Scripted panics that are about to happen
    /// (`PrepareStep::HoldThenPanic`).
    panics: u64,
}

impl Probe {
    pub fn new(counter: Option<fn() -> u64>) -> Arc<Probe> {
        Arc::new(Probe {
            state: Mutex::new(ProbeState::default()),
            changed: Condvar::new(),
            readings: std::array::from_fn(|_| AtomicU64::new(0)),
            counter,
            crops: Mutex::new(([None; 64], 0)),
            current: AtomicU32::new(0),
            stands: std::array::from_fn(|_| AtomicBool::new(false)),
            draws: std::array::from_fn(|_| std::array::from_fn(|_| AtomicU8::new(0))),
            tracks: std::array::from_fn(|_| AtomicU64::new(0)),
            forgets: AtomicU64::new(0),
            rects: std::array::from_fn(|_| AtomicU64::new(0)),
            lights: std::array::from_fn(|_| AtomicU32::new(0)),
            built_kinds: std::array::from_fn(|_| AtomicU8::new(0)),
            segmenter_kinds: std::array::from_fn(|_| AtomicU8::new(0)),
            off_worker: AtomicU64::new(0),
        })
    }

    /// The kind of each build of the scripted segmenter's factory, in
    /// order, failed builds included.
    pub fn segmenter_kinds(&self) -> Vec<SegmenterKind> {
        let codes = self
            .segmenter_kinds
            .iter()
            .map(|code| code.load(Ordering::SeqCst));
        codes
            .map_while(|code| match code {
                1 => Some(SegmenterKind::Landscape),
                2 => Some(SegmenterKind::Multiclass),
                _ => None,
            })
            .collect()
    }

    /// The mask kind of each build of the scripted cover's factory, in
    /// order, failed builds included.
    pub fn built_kinds(&self) -> Vec<MaskKind> {
        let codes = self
            .built_kinds
            .iter()
            .map(|code| code.load(Ordering::SeqCst));
        codes.map_while(kind_of).collect()
    }

    /// The rectangle of the first region of frame `n`'s plan a scripted
    /// cover was handed, if it had one.
    pub fn first_rect(&self, n: u32) -> Option<PixelRect> {
        let packed = self.rects[n as usize].load(Ordering::SeqCst);
        let part = |shift: u32| (packed >> shift) as u16;
        (packed != 0).then(|| PixelRect {
            x: i32::from(part(48) as i16),
            y: i32::from(part(32) as i16),
            width: u32::from(part(16)),
            height: u32::from(part(0)),
        })
    }

    /// The mask light a scripted cover read for frame `n` through
    /// `CoverInput::mask_light`; 0 for a frame no cover was handed.
    pub fn mask_light(&self, n: u32) -> f32 {
        f32::from_bits(self.lights[n as usize].load(Ordering::SeqCst))
    }

    /// How many times a scripted cover was told to forget its mask poses.
    pub fn forgets(&self) -> u64 {
        self.forgets.load(Ordering::SeqCst)
    }

    /// Records, for frame `n` below 64, whether `input`'s plan asked to
    /// stand, its regions' draw choices (the first four) and the mask light
    /// the input gives. Allocates nothing.
    fn record_plan(&self, n: u32, input: &CoverInput<'_>) {
        let (Some(stand), Some(draws)) = (self.stands.get(n as usize), self.draws.get(n as usize))
        else {
            return;
        };
        stand.store(input.stand().is_some(), Ordering::SeqCst);
        let first = input.regions().first().and_then(|region| region.track());
        let track = first.map_or(0, |id| u64::from(id.0) + 1);
        self.tracks[n as usize].store(track, Ordering::SeqCst);
        let rect = input.regions().first().map(|region| region.rect());
        let packed = rect.map_or(0, |rect| {
            let part = |value: u64, shift: u32| (value & 0xFFFF) << shift;
            part(rect.x as u16 as u64, 48)
                | part(rect.y as u16 as u64, 32)
                | part(u64::from(rect.width), 16)
                | part(u64::from(rect.height), 0)
        });
        self.rects[n as usize].store(packed, Ordering::SeqCst);
        let light = input.mask_light().to_bits();
        self.lights[n as usize].store(light, Ordering::SeqCst);
        let mut regions = input.regions().iter();
        for draw in draws {
            let code = regions.next().map_or(0, |region| draw_code(region.draw()));
            draw.store(code, Ordering::SeqCst);
        }
    }

    /// Whether the plan of frame `n` a scripted cover was handed asked to
    /// stand; false for a frame no cover was handed.
    pub fn stand_requested(&self, n: u32) -> bool {
        self.stands[n as usize].load(Ordering::SeqCst)
    }

    /// The draw choices of the regions of frame `n`'s plan a scripted cover
    /// was handed, in order (at most four).
    pub fn draws(&self, n: u32) -> Vec<RegionDraw> {
        let codes = self.draws[n as usize].iter();
        codes
            .filter_map(|code| draw_of(code.load(Ordering::SeqCst)))
            .collect()
    }

    /// The track of the first region of frame `n`'s plan a scripted cover
    /// was handed, if it had one.
    pub fn first_track(&self, n: u32) -> Option<u32> {
        let track = self.tracks[n as usize].load(Ordering::SeqCst);
        track.checked_sub(1).map(|id| id as u32)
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

    /// Blocks the scripted stage's thread until the test releases this
    /// hold ([`Probe::release`] or `release_all`); no time ends it. The
    /// product catches a panic on its threads and answers it (a detector's
    /// or landmarker's restarts the stages and makes inference unavailable,
    /// a cover's drops the frame and rebuilds the cover, a preparation's
    /// clears its mark, a segmenter's is taken as a failed run, or as a
    /// failed build when it was building), so a time limit here would turn
    /// a slow machine into another scenario than the one the test scripted.
    ///
    /// A test that never releases a hold still ends: its own next wait
    /// fails after [`GUARD`], and the harness's and the feed's drop then
    /// call `release_all` (also on an unwinding test). The one shape left
    /// to the runner's timeout: a call on the test thread that joins the
    /// output thread (a stop) while a cover is held and before it is
    /// released, since the cover runs on the output thread.
    fn hold(&self) {
        let mut state = self.lock();
        let index = state.holds;
        state.holds += 1;
        self.changed.notify_all();
        while state.releases <= index {
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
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

    /// Waits until `calls` calls were counted (on the preparation's
    /// probe: preparations that returned a segmenter).
    pub fn wait_calls(&self, calls: u64) {
        self.wait(|state| state.calls >= calls);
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

    /// The frame number of the first scripted segmenter run that was held,
    /// if one was. Recorded before that run's frame counts as seen, so after
    /// [`Probe::wait_frame`] for frame `n` it says whether `n` was held.
    pub fn held_frame(&self) -> Option<u32> {
        self.lock().held_frame
    }

    /// Records `n` as the held frame unless one was recorded before.
    fn note_held_frame(&self, n: u32) {
        self.change(|state| {
            state.held_frame.get_or_insert(n);
        });
    }

    /// Waits until `panics` scripted panics were reached (each counted
    /// right before it is raised). The count comes before the unwind, and
    /// so before whatever the product does on it (a preparation's in-flight
    /// guard clearing the source's mark): a caller waits for that effect by
    /// frames (a later loop's switch), not by this count.
    pub fn wait_panics(&self, panics: u64) {
        self.wait(|state| state.panics >= panics);
    }

    /// Waits until `holds` holds were entered.
    pub fn wait_held(&self, holds: u64) {
        self.wait(|state| state.holds >= holds);
    }

    /// Waits until exactly `alive` of the stage's models are alive.
    pub fn wait_alive(&self, alive: u64) {
        self.wait(|state| state.alive == alive);
    }

    /// Waits until at least `built` builds of the matte thread's factory
    /// (the scripted one, or one given to `Setup::start_with_segmenter`)
    /// have finished (held or failed builds do not count, nor does a
    /// prepared segmenter). What it is for: the matte thread's
    /// build takes whichever input is waiting and does not run it, so a
    /// test delivers the frame after its first effect frame only once the
    /// build is done; otherwise that next frame may be the one built on,
    /// and a wait for its run never ends.
    pub fn wait_built(&self, built: u64) {
        self.wait(|state| state.built >= built);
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
            Step::HoldDetected(detections) => {
                self.probe.hold();
                self.out.clear();
                self.out.extend(detections.into_iter().flatten());
                return Ok(&self.out);
            }
            Step::Detected(detections) => {
                self.out.clear();
                self.out.extend(detections.into_iter().flatten());
                return Ok(&self.out);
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

/// A cover scripted by frame number over `inner` (the real `FrameCover`
/// unless a test needs another), counting `forget_mask_poses` and passing
/// it on. The real cover draws a `NotCovering` plan (covering switched
/// off) as the camera picture unchanged when no background effect is
/// chosen, so the covering tests can see a bare frame.
pub struct ScriptedCover<C = FrameCover> {
    inner: C,
    script: Script<CoverStep>,
    probe: Arc<Probe>,
    /// When set, the kind of the settings this cover was built for, which
    /// it stamps at pixel (1, 0) of every frame it draws ([`stamped_kind`]).
    stamp: Option<MaskKind>,
}

impl<C> ScriptedCover<C> {
    /// A cover drawing `inner` on every frame, with a probe of its own.
    pub fn over(inner: C) -> ScriptedCover<C> {
        let probe = Probe::new(None);
        probe.change(|state| state.alive += 1);
        ScriptedCover {
            inner,
            script: script(|_| CoverStep::Draw),
            probe,
            stamp: None,
        }
    }

    pub fn probe(&self) -> &Arc<Probe> {
        &self.probe
    }

    /// Writes the stamp of [`ScriptedCover::stamp`] at pixel (1, 0).
    fn stamp(&self, out: &mut FrameMut<'_>) {
        if let (Some(kind), Some(row)) = (self.stamp, out.row_mut(0))
            && let Some(pixel) = row.get_mut(4..8)
        {
            pixel.copy_from_slice(&[kind_code(kind), STAMP[0], STAMP[1], 0xFF]);
        }
    }
}

impl<C: Cover> Cover for ScriptedCover<C> {
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let n = input.frame().row(0).and_then(frame_number).unwrap_or(0);
        self.probe.record_plan(n, input);
        self.probe.enter(n);
        match (self.script)(n) {
            CoverStep::Draw => {}
            CoverStep::Hold => self.probe.hold(),
            CoverStep::Panic => panic!("scripted cover panic"),
            CoverStep::CopyThenFail(error) => {
                copy_camera_rows(&input.frame(), &mut out);
                return Err(error);
            }
            CoverStep::BlursMask => {
                self.inner.cover(input, out.reborrow())?;
                input.blurred_instead_of_mask();
                self.stamp(&mut out);
                return Ok(());
            }
        }
        self.inner.cover(input, out.reborrow())?;
        self.stamp(&mut out);
        Ok(())
    }

    fn forget_mask_poses(&mut self) {
        self.probe.forgets.fetch_add(1, Ordering::SeqCst);
        self.inner.forget_mask_poses();
    }
}

impl<C> Drop for ScriptedCover<C> {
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
    /// Present, with point set `k` of [`Setup::generated`] as it is, not
    /// placed from the crop.
    Generated(usize),
}

/// Point sets made before the loop starts, shared with the landmarker.
pub type PointSets = Arc<Vec<[MeshPoint; MESH_POINTS]>>;

/// Where the scripted landmarker puts its points, from the centre of the
/// crop it was handed: so the crop the follower makes from them (centred on
/// their bounds) differs from the detection crop of the same face.
const POINTS_OFFSET: [f32; 2] = [3.0, 2.0];

/// A landmark model scripted by frame number, as [`ScriptedDetector`] is,
/// and by face where [`Setup::face_landmarks`] is given.
pub struct ScriptedLandmarker {
    script: Script<LandmarkStep>,
    /// Steps for face A and face B by frame number, in place of `script`.
    faces: Option<Script<[LandmarkStep; 2]>>,
    /// The point sets [`LandmarkStep::Generated`] names.
    generated: PointSets,
    probe: Arc<Probe>,
    /// The frame of the last run, for `frame_done`'s step.
    current: Option<u32>,
}

/// 0 for face A, 1 for face B: the face whose centre is nearer `x`.
fn face_nearer(x: f32) -> usize {
    let centre = |face: PixelRect| face.x as f32 + 0.5 * face.width as f32;
    usize::from((x - centre(face_b())).abs() < (x - centre(face_a())).abs())
}

impl ScriptedLandmarker {
    /// The step of frame `n` for the face `crop` is on.
    fn step(&self, n: u32, crop: LandmarkCrop) -> LandmarkStep {
        match &self.faces {
            Some(faces) => faces(n)[face_nearer(crop.parts().0[0])],
            None => (self.script)(n),
        }
    }

    /// Whether `frame_done` panics after the runs of frame `n`.
    fn panics_when_done(&self, n: u32) -> bool {
        let done = |step| matches!(step, LandmarkStep::PanicInFrameDone);
        match &self.faces {
            Some(faces) => faces(n).into_iter().any(done),
            None => done((self.script)(n)),
        }
    }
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
        self.probe.current.store(n, Ordering::SeqCst);
        self.probe.enter(n);
        self.probe.record_crop(n, crop);
        let logit = match self.step(n, crop) {
            LandmarkStep::Present | LandmarkStep::PanicInFrameDone => 5.0,
            LandmarkStep::Absent => -5.0,
            LandmarkStep::Fail(error) => return Err(error),
            LandmarkStep::PanicInRun => panic!("scripted landmarker panic"),
            LandmarkStep::Hold => {
                self.probe.hold();
                5.0
            }
            LandmarkStep::Generated(k) => {
                *out = self.generated[k];
                return Ok(5.0);
            }
        };
        write_points(crop, out);
        Ok(logit)
    }

    fn frame_done(&mut self) {
        if self
            .current
            .take()
            .is_some_and(|n| self.panics_when_done(n))
        {
            panic!("scripted landmarker panic in frame_done");
        }
    }
}

impl Drop for ScriptedLandmarker {
    fn drop(&mut self) {
        self.probe.change(|state| state.alive -= 1);
    }
}

/// A gate's verdict for one face in one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateStep {
    /// Neither fact: no mask starts or stays.
    NotReady,
    /// Both facts: a mask may start and stay.
    Ready,
    /// `ready` alone: a mask already shown stays, none starts.
    Keep,
    /// The product's gate's answer for the face (`MaskReady`) under the
    /// kind it is asked with: `garim_vision::mask_ready` and the
    /// nose-and-mouth test on that kind's mask.
    Real,
    Panic,
}

/// What a gate answered, as one byte of [`GateRecord`]'s per-frame record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    NotAsked,
    NotReady,
    KeepOnly,
    ReadyToStart,
}

impl Verdict {
    fn of(readiness: Readiness) -> Verdict {
        match (readiness.ready, readiness.ready_to_start) {
            (true, true) => Verdict::ReadyToStart,
            (true, false) => Verdict::KeepOnly,
            // `ready_to_start` without `ready` is not an answer a gate
            // gives; it is recorded as a refusal.
            (false, _) => Verdict::NotReady,
        }
    }

    fn code(self) -> u8 {
        self as u8
    }

    fn from_code(code: u8) -> Verdict {
        match code {
            1 => Verdict::NotReady,
            2 => Verdict::KeepOnly,
            3 => Verdict::ReadyToStart,
            _ => Verdict::NotAsked,
        }
    }
}

/// What a [`ScriptedGate`] was asked, in fixed atomic arrays (recording
/// allocates nothing). It keeps no point: per call, only the mean `x` of
/// the points it was handed, which says whose points they were.
// One number per call of synthetic points, for the tests only; a product
// gate keeps nothing.
pub struct GateRecord {
    /// Per frame number below 64, the calls in that frame.
    asked: [AtomicU32; 64],
    /// The first 128 calls: frame number in the high half, the mean `x`'s
    /// bits in the low half.
    calls: [AtomicU64; 128],
    count: AtomicUsize,
    /// Per frame number below 64, the [`Verdict`] of the last answer given
    /// in that frame; frames from 64 on are not kept.
    verdicts: [AtomicU8; 64],
}

impl GateRecord {
    fn new() -> Arc<GateRecord> {
        Arc::new(GateRecord {
            asked: std::array::from_fn(|_| AtomicU32::new(0)),
            calls: std::array::from_fn(|_| AtomicU64::new(0)),
            count: AtomicUsize::new(0),
            verdicts: std::array::from_fn(|_| AtomicU8::new(0)),
        })
    }

    fn answered(&self, n: u32, readiness: Readiness) {
        if let Some(verdict) = self.verdicts.get(n as usize) {
            verdict.store(Verdict::of(readiness).code(), Ordering::SeqCst);
        }
    }

    /// What the gate last answered in frame `n`.
    pub fn verdict(&self, n: u32) -> Verdict {
        Verdict::from_code(self.verdicts[n as usize].load(Ordering::SeqCst))
    }

    fn note(&self, n: u32, points: &[MeshPoint; MESH_POINTS]) {
        if let Some(asked) = self.asked.get(n as usize) {
            asked.fetch_add(1, Ordering::SeqCst);
        }
        let mean = points.iter().map(|point| point.x).sum::<f32>() / MESH_POINTS as f32;
        let at = self.count.fetch_add(1, Ordering::SeqCst);
        if let Some(call) = self.calls.get(at) {
            call.store(
                u64::from(n) << 32 | u64::from(mean.to_bits()),
                Ordering::SeqCst,
            );
        }
    }

    /// The calls in frame `n`.
    pub fn asked(&self, n: u32) -> u32 {
        self.asked[n as usize].load(Ordering::SeqCst)
    }

    /// Every call so far.
    pub fn total(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// For each call in frame `n`, in order, the face whose centre is
    /// nearer the mean `x` of the points it was handed (0: A, 1: B).
    pub fn points_of(&self, n: u32) -> Vec<usize> {
        let recorded = self.calls.iter().take(self.total());
        let calls = recorded.map(|call| call.load(Ordering::SeqCst));
        calls
            .filter(|call| (call >> 32) as u32 == n)
            .map(|call| face_nearer(f32::from_bits(call as u32)))
            .collect()
    }
}

/// A gate scripted by frame number (the scripted landmarker's last run,
/// which on the inference thread is this frame's) and by face (face B's
/// box, else face A). Works only with the scripted landmarker.
pub struct ScriptedGate {
    verdicts: Script<[GateStep; 2]>,
    landmarker: Arc<Probe>,
    record: Arc<GateRecord>,
    /// The product's gate, which [`GateStep::Real`] asks.
    product: MaskReady,
}

impl Default for ScriptedGate {
    /// Not ready for every face, reading a landmarker probe of its own: for
    /// a loop whose gate is never asked.
    fn default() -> ScriptedGate {
        ScriptedGate {
            verdicts: script(|_| [GateStep::NotReady; 2]),
            landmarker: Probe::new(None),
            record: GateRecord::new(),
            product: MaskReady::new(),
        }
    }
}

impl MaskGate for ScriptedGate {
    fn readiness(
        &self,
        kind: MaskKind,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> Readiness {
        let n = self.landmarker.current.load(Ordering::SeqCst);
        self.record.note(n, points);
        let face = usize::from(track.rect() == face_b());
        let (ready, ready_to_start) = match (self.verdicts)(n)[face] {
            GateStep::NotReady => (false, false),
            GateStep::Ready => (true, true),
            GateStep::Keep => (true, false),
            GateStep::Real => {
                let answer = self.product.readiness(kind, track, points, size);
                (answer.ready, answer.ready_to_start)
            }
            GateStep::Panic => panic!("scripted gate panic"),
        };
        let answer = Readiness {
            ready,
            ready_to_start,
        };
        self.record.answered(n, answer);
        answer
    }
}

/// A frontal face from `garim_vision`'s generator, centred in the
/// harness's frame, and what it measures there: its box, the smaller of the
/// detector's and the landmarks' eye distances (the gate's size floors are
/// 16 px to keep a mask and 17.94 px to start one; the detector's comes in
/// whole pixels, so each face stays a pixel or more from both), and the
/// verdicts of `garim_vision::mask_ready` and of the product's gate.
pub struct GeneratedFace {
    pub eye_distance: f32,
    pub rect: PixelRect,
    pub smaller_eye_distance: f32,
    /// `garim_vision::mask_ready`'s verdict.
    pub verdict: Verdict,
    /// The product's gate's verdict under the dental kind (`MaskReady`).
    pub product_verdict: Verdict,
    /// How far the detector's nose point is moved from where the generator
    /// puts it, in whole pixels, in the detection the loop is handed.
    pub nose_shift: [i32; 2],
}

/// May start a mask.
pub const READY_FACE: GeneratedFace = GeneratedFace {
    eye_distance: 20.0,
    rect: PixelRect {
        x: 39,
        y: 5,
        width: 50,
        height: 64,
    },
    smaller_eye_distance: 21.0,
    verdict: Verdict::ReadyToStart,
    product_verdict: Verdict::ReadyToStart,
    nose_shift: [0, 0],
};

/// May keep a mask, not start one.
pub const KEEP_ONLY_FACE: GeneratedFace = GeneratedFace {
    eye_distance: 16.2,
    rect: PixelRect {
        x: 43,
        y: 10,
        width: 42,
        height: 53,
    },
    smaller_eye_distance: 17.0,
    verdict: Verdict::KeepOnly,
    product_verdict: Verdict::KeepOnly,
    nose_shift: [0, 0],
};

/// May neither keep nor start a mask.
pub const REFUSED_FACE: GeneratedFace = GeneratedFace {
    eye_distance: 14.0,
    rect: PixelRect {
        x: 46,
        y: 14,
        width: 36,
        height: 45,
    },
    smaller_eye_distance: 14.0,
    verdict: Verdict::NotReady,
    product_verdict: Verdict::NotReady,
    nose_shift: [0, 0],
};

/// The ready face with the detector's nose point moved 16 px up, off the
/// shipped mask (measured: uncovered from 14 px on), while
/// `garim_vision::mask_ready` still lets it start a mask: the nose-and-mouth
/// test alone refuses it.
pub const NOSE_OUT_FACE: GeneratedFace = GeneratedFace {
    verdict: Verdict::ReadyToStart,
    product_verdict: Verdict::NotReady,
    nose_shift: [0, -16],
    ..READY_FACE
};

impl GeneratedFace {
    /// The face's 478 points and track (its detector's nose moved by
    /// `nose_shift`), after asserting that it measures as stated at the
    /// harness's frame size, through both gates, its box not clipped by the
    /// frame.
    pub fn generate(&self) -> ([MeshPoint; MESH_POINTS], FaceTrack) {
        let spec = FaceSpec {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            centre: [WIDTH as f32 / 2.0, HEIGHT as f32 / 2.0],
            eye_distance: self.eye_distance,
        };
        let (points, track) = plausible_face(spec, size()).expect("a generated face");
        let track = nose_moved(&track, self.nose_shift);
        let at = self.eye_distance;
        let verdict = Verdict::of(garim_vision::mask_ready(&track, &points, size()));
        assert_eq!(verdict, self.verdict, "{at} px");
        let product = MaskReady::new().readiness(MaskKind::Dental, &track, &points, size());
        assert_eq!(Verdict::of(product), self.product_verdict, "{at} px");
        let (detector, landmarks) = eye_distances(&track, &points).expect("eye distances");
        let smaller = detector.min(landmarks);
        assert!(
            (smaller - self.smaller_eye_distance).abs() <= 0.05,
            "{at} px: {smaller}"
        );
        let rect = track.rect();
        assert_eq!(rect, self.rect, "{at} px");
        let inside = rect.x > 0
            && rect.y > 0
            && rect.x + (rect.width as i32) < WIDTH as i32
            && rect.y + (rect.height as i32) < HEIGHT as i32;
        assert!(inside, "{at} px: clipped {rect:?}");
        (points, track)
    }
}

/// `track` with its detector's nose point moved by `shift`.
fn nose_moved(track: &FaceTrack, shift: [i32; 2]) -> FaceTrack {
    let Observation::Detected(mut five) = track.observation() else {
        panic!("a generated track is detected");
    };
    five.nose_tip.x += shift[0];
    five.nose_tip.y += shift[1];
    let observation = Observation::Detected(five);
    FaceTrack::new(track.id(), track.rect(), track.score(), observation).expect("a track")
}

/// The detector's step for `track`: its box, score and five points.
pub fn detected(track: &FaceTrack) -> Step {
    let Observation::Detected(five) = track.observation() else {
        panic!("a generated track is detected");
    };
    let detection = Detection::new(track.rect(), track.score(), five).expect("a detection");
    Step::Detected([Some(detection), None])
}

/// A setup under the mask hold with [`GateStep::Real`] for every face, in
/// which frame `n` shows `faces[which(n)]`: the detector reports its
/// detection and the landmarker copies its points. The faces are generated
/// (and their measures asserted) before the loop starts.
pub fn real_gate_setup(faces: &[&GeneratedFace], which: fn(u32) -> usize) -> Setup {
    let (points, steps): (Vec<_>, Vec<_>) = faces
        .iter()
        .map(|face| {
            let (points, track) = face.generate();
            (points, detected(&track))
        })
        .unzip();
    Setup {
        detect: script(move |n| steps[which(n)]),
        landmarks: script(move |n| LandmarkStep::Generated(which(n))),
        generated: Arc::new(points),
        verdicts: script(|_| [GateStep::Real; 2]),
        settings: mask_hold_settings(),
        ..Setup::default()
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
    /// How long the loop really waits for each frame; `Real` by default.
    pub frame_wait: FrameWait,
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
    /// With `Preview::On`, the harness takes the reader but does not ask for
    /// pictures, and lets the loop send before anything asks: for the one
    /// test that shows why the harness asks before the loop can send.
    pub preview_wanted_late: bool,
    /// Receives `("output", class)` from the camera factory on the output
    /// thread, and `("inference", class)` from the detector factory's first
    /// build on the inference thread. Read by [`Setup::start`] and its
    /// `start_with_*` siblings only, not by [`Setup::start_loop`].
    pub thread_report: Option<mpsc::Sender<(&'static str, ThreadClass)>>,
    /// The scripted landmarker's step per frame number.
    pub landmarks: Script<LandmarkStep>,
    /// Build `k` (from 0) of the landmarker fails with this, if any.
    pub landmarker_builds: Script<Option<StageError>>,
    /// Build `k` (from 0) of the landmarker blocks, before the build script
    /// is read, until the test releases it (`Probe::release` on
    /// `Harness::landmarker`; it counts as one of that probe's holds).
    pub landmarker_build_holds: Script<bool>,
    /// The scripted landmarker's steps for face A and face B per frame
    /// number, in place of `landmarks`, which then goes unused.
    pub face_landmarks: Option<Script<[LandmarkStep; 2]>>,
    /// The point sets [`LandmarkStep::Generated`] names, made before the
    /// loop starts.
    pub generated: PointSets,
    /// The scripted gate's verdicts for face A and face B per frame number.
    pub verdicts: Script<[GateStep; 2]>,
    /// The scripted segmenter's step per input's frame number.
    pub segment: Script<SegmentStep>,
    /// Build `k` (from 0) of the segmenter.
    pub segmenter_builds: Script<SegmentBuild>,
    /// Where the run's choice of segmenter starts; landscape by default.
    pub segmenter_choice: SegmenterKind,
    /// A run's choice to share with this loop in place of a new one from
    /// `segmenter_choice`, as one `Source` shares its choice with each
    /// loop it starts.
    pub shared_choice: Option<Arc<SegmenterChoice>>,
    /// The scripted segmenter's step per input's frame number when it is of
    /// the multiclass kind; `None`: `segment` for both kinds.
    pub multiclass_segment: Option<Script<SegmentStep>>,
    /// The loop's preparation of the multiclass model, by preparation
    /// number ([`Setup::preparation`]); `None`: the loop has no worker and
    /// never asks.
    pub prepare: Option<Script<PrepareStep>>,
    /// The source's one-preparation-at-a-time mark, shared with another
    /// loop of the same source; `None`: a new one.
    pub preparing: Option<Arc<Preparing>>,
    /// A whole-frame picture of this colour in the artwork: the picture
    /// background's backdrop, told apart from the cover's colour.
    pub whole_frame: Option<[u8; 4]>,
    /// The scripted cover stamps the mask kind it was built for at pixel
    /// (1, 0) of every frame it draws ([`stamped_kind`]); off by default,
    /// so no other test's pixels change.
    pub stamp_kind: bool,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup {
            detect: script(|_| one(face_a())),
            cover: script(|_| CoverStep::Draw),
            landmarks: script(|_| LandmarkStep::Present),
            landmarker_builds: script(|_| None),
            landmarker_build_holds: script(|_| false),
            face_landmarks: None,
            generated: Arc::default(),
            verdicts: script(|_| [GateStep::NotReady; 2]),
            segment: script(|_| SegmentStep::Probabilities(1.0)),
            segmenter_builds: script(|_| SegmentBuild::Ok),
            segmenter_choice: SegmenterKind::Landscape,
            shared_choice: None,
            multiclass_segment: None,
            prepare: None,
            preparing: None,
            whole_frame: None,
            stamp_kind: false,
            detector_builds: script(|_| None),
            cover_builds: script(|_| None),
            camera_fails: None,
            camera: Box::new(|_| {}),
            settings: settings(FaceLostSetting::StrongBlur),
            limits: PACED,
            frame_wait: FrameWait::Real,
            size: size(),
            ring: 64,
            capture_size: size(),
            counter: None,
            clock_panics_at: None,
            inference_clock_panics: Arc::new(AtomicBool::new(false)),
            preview: Preview::Off,
            preview_wanted_late: false,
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
    /// The scripted segmenter's own probe; its runs are its calls.
    pub segmenter: Arc<Probe>,
    /// The scripted preparation's probe ([`Setup::preparation`]): its
    /// builds are the preparations made, its holds those held; a prepared
    /// segmenter's runs and its life (`alive`) are counted on `segmenter`.
    pub preparation: Arc<Probe>,
    /// The source's one-preparation-at-a-time mark, for a second loop of
    /// the same source (`Setup::preparing`).
    pub preparing: Arc<Preparing>,
    /// The run's choice of segmenter, as the loop shares it.
    pub choice: Arc<SegmenterChoice>,
    /// What the scripted gate was asked.
    pub gate: Arc<GateRecord>,
    /// The preview's reader for `Preview::On`, wanting pictures from before
    /// the first frame sent unless [`Setup::preview_wanted_late`] was set.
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
            (self.size, self.whole_frame, self.stamp_kind),
        );
        let landmarker = self.scripted_landmarker();
        let segmenter = self.scripted_segmenter();
        self.launch(
            detector,
            make_detector,
            landmarker,
            segmenter,
            cover,
            make_cover,
        )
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
            (self.size, self.whole_frame, self.stamp_kind),
        );
        let landmarker = (Probe::new(self.counter), make_landmarker);
        let segmenter = self.scripted_segmenter();
        self.launch(
            detector,
            make_detector,
            landmarker,
            segmenter,
            cover,
            make_cover,
        )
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
            (
                Arc::clone(&self.landmarks),
                self.face_landmarks.clone(),
                Arc::clone(&self.generated),
            ),
            (
                Arc::clone(&self.landmarker_build_holds),
                Arc::clone(&self.landmarker_builds),
            ),
        );
        (probe, make)
    }

    /// This setup with a preparation of the multiclass model scripted by
    /// `steps` (its segmenter answers `multiclass_segment`, else
    /// `segment`), and the run's choice allowing that model: the loop
    /// starts on the landscape model and switches when a preparation is
    /// ready.
    pub fn preparation(self, steps: Script<PrepareStep>) -> Setup {
        Setup {
            prepare: Some(steps),
            segmenter_choice: SegmenterKind::Multiclass,
            ..self
        }
    }

    /// The run's choice: the shared one, or a new one at `segmenter_choice`.
    fn choice(&self) -> Arc<SegmenterChoice> {
        self.shared_choice
            .clone()
            .unwrap_or_else(|| Arc::new(SegmenterChoice::new(self.segmenter_choice)))
    }

    /// The scripted segmenter's probe and its landscape factory, the run's
    /// choice, and the side given to `Pipeline::start`: with
    /// [`Setup::preparation`], the scripted preparation (counted on the
    /// returned preparation probe) under the source's mark.
    #[expect(
        clippy::type_complexity,
        reason = "the parts `launch` takes, named once for their one caller"
    )]
    fn scripted_segmenter(
        &self,
    ) -> (
        Arc<Probe>,
        impl FnMut() -> Result<ScriptedSegmenter, StageError> + Send + use<>,
        Arc<SegmenterChoice>,
        (
            Arc<Probe>,
            Arc<Preparing>,
            SegmenterSide<
                ScriptedSegmenter,
                impl FnMut() -> Result<ScriptedSegmenter, StageError> + Send + use<>,
            >,
        ),
    ) {
        let probe = Probe::new(self.counter);
        let choice = self.choice();
        let make = segmenter_factory(
            &probe,
            (Arc::clone(&self.segment), self.multiclass_segment.clone()),
            Arc::clone(&self.segmenter_builds),
        );
        let prepared = Probe::new(None);
        let preparing = self.preparing.clone().unwrap_or_default();
        let multiclass = self
            .multiclass_segment
            .clone()
            .unwrap_or_else(|| Arc::clone(&self.segment));
        let prepare = self
            .prepare
            .clone()
            .map(|steps| preparation_factory(&prepared, &probe, multiclass, steps));
        let side =
            SegmenterSide::with_preparation(Arc::clone(&choice), Arc::clone(&preparing), prepare);
        (probe, make, choice, (prepared, preparing, side))
    }

    /// Starts with the factory `make` returns in place of the scripted
    /// segmenter; its script and build script go unused. `make` is handed
    /// `Harness::segmenter`'s probe, which counts every call of the factory
    /// as a build (whatever it returns); runs reach the probe only through
    /// a wrapper such as [`ProbedSegmenter`].
    pub fn start_with_segmenter<S, F>(self, make: impl FnOnce(Arc<Probe>) -> F) -> Harness
    where
        S: Segment + Send + 'static,
        F: FnMut() -> Result<S, StageError> + Send + 'static,
    {
        self.start_with_segmenter_and_preparation(make, None::<fn() -> Result<S, StageError>>)
    }

    /// As [`Setup::start_with_segmenter`], with `prepare` as the loop's
    /// preparation of the multiclass model (`None`: no worker), under the
    /// source's mark (`Setup::preparing`, or a new one).
    pub fn start_with_segmenter_and_preparation<S, F, P>(
        self,
        make: impl FnOnce(Arc<Probe>) -> F,
        prepare: Option<P>,
    ) -> Harness
    where
        S: Segment + Send + 'static,
        F: FnMut() -> Result<S, StageError> + Send + 'static,
        P: FnMut() -> Result<S, StageError> + Send + 'static,
    {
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
            (self.size, self.whole_frame, self.stamp_kind),
        );
        let landmarker = self.scripted_landmarker();
        let probe = Probe::new(self.counter);
        let mut built = make(Arc::clone(&probe));
        let counted = Arc::clone(&probe);
        let make_segmenter = move || {
            counted.change(|state| state.builds += 1);
            let made = built();
            if made.is_ok() {
                counted.change(|state| state.built += 1);
            }
            made
        };
        let choice = self.choice();
        let preparing: Arc<Preparing> = self.preparing.clone().unwrap_or_default();
        let side =
            SegmenterSide::with_preparation(Arc::clone(&choice), Arc::clone(&preparing), prepare);
        let segmenter = (
            probe,
            make_segmenter,
            choice,
            (Probe::new(None), preparing, side),
        );
        self.launch(
            detector,
            make_detector,
            landmarker,
            segmenter,
            cover,
            make_cover,
        )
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
        let segmenter = self.scripted_segmenter();
        self.launch(
            detector,
            make_detector,
            landmarker,
            segmenter,
            cover,
            make_cover,
        )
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
            (self.size, self.whole_frame, self.stamp_kind),
        );
        let landmarker = self.scripted_landmarker();
        let segmenter = self.scripted_segmenter();
        self.launch(
            detector,
            make_detector,
            landmarker,
            segmenter,
            cover,
            make_cover,
        )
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
        let segmenter = self.scripted_segmenter();
        self.launch(
            detector,
            make_detector,
            landmarker,
            segmenter,
            cover,
            make_cover,
        )
    }

    #[expect(
        clippy::type_complexity,
        reason = "the segmenter's parts as `scripted_segmenter` names them"
    )]
    fn launch<
        D: Detect + 'static,
        L: Landmarks + 'static,
        S: Segment + Send + 'static,
        P: FnMut() -> Result<S, StageError> + Send + 'static,
        C: Cover + 'static,
    >(
        self,
        detector: Arc<Probe>,
        make_detector: impl FnMut() -> Result<D, StageError> + Send + 'static,
        (landmarker, make_landmarker): (
            Arc<Probe>,
            impl FnMut() -> Result<L, StageError> + Send + 'static,
        ),
        (segmenter, make_segmenter, choice, (preparation, preparing, side)): (
            Arc<Probe>,
            impl FnMut() -> Result<S, StageError> + Send + 'static,
            Arc<SegmenterChoice>,
            (Arc<Probe>, Arc<Preparing>, SegmenterSide<S, P>),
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
        // The output thread calls the camera factory first, and sends the
        // start-up neutral frame right after it. With the preview on, the
        // factory waits until the harness has asked for pictures, so that
        // frame has one. Nothing bounds the wait: the harness's send ends it,
        // and so does the sender's drop, which comes before the pipeline's
        // when a panic falls between the start and the send (see the
        // re-binding of `release` below). One
        // path is left to the runner's timeout: `Pipeline::start` failing
        // after the output thread's spawn because a later thread cannot be
        // spawned; its drop then joins that thread while the sender is
        // still held here. `start_loop` does not come here.
        let (release, gate) = mpsc::channel::<()>();
        let gated = self.preview == Preview::On;
        let make_camera = move || {
            if gated {
                let _ = gate.recv();
            }
            if let Some(report) = output_report {
                let _ = report.send(("output", platform::current_thread_class()));
            }
            make_camera()
        };
        let (gate, gate_record) = scripted_gate(self.verdicts, &landmarker);
        let receiver = receivers.remove(0);
        // `Real` goes through `Pipeline::start` itself, not the other entry
        // with the same value, so a test under it starts the product's loop.
        let started = match self.frame_wait {
            FrameWait::Real => Pipeline::start(
                receiver,
                self.size,
                make_camera,
                make_detector,
                make_landmarker,
                make_segmenter,
                side,
                gate,
                make_cover,
                self.settings,
                self.limits,
                PolicyConfig::default(),
                read_clock,
                self.preview,
            ),
            FrameWait::Quiet => Pipeline::start_with_frame_wait(
                receiver,
                self.size,
                make_camera,
                make_detector,
                make_landmarker,
                make_segmenter,
                side,
                gate,
                make_cover,
                self.settings,
                self.limits,
                PolicyConfig::default(),
                read_clock,
                self.preview,
                QUIET_WAIT,
            ),
        };
        let mut pipeline = started.unwrap();
        // Declared after `pipeline`, so that when a panic falls between here
        // and the send below it drops first and the camera factory's wait
        // ends before the pipeline's drop joins the output thread.
        let release = release;
        let preview = pipeline.take_preview();
        if let Some(reader) = preview.as_ref().filter(|_| !self.preview_wanted_late) {
            reader.want(true);
        }
        let _ = release.send(());
        drop(release);
        Harness {
            capture: Some(camera),
            pipeline: Some(pipeline),
            observer,
            detector,
            cover,
            landmarker,
            segmenter,
            preparation,
            preparing,
            choice,
            gate: gate_record,
            preview,
            size: self.size,
            clock,
            cursor: 0,
        }
    }
}

/// A gate answering `verdicts`, reading the frame number from the
/// landmarker probe `landmarker`, and its record.
fn scripted_gate(
    verdicts: Script<[GateStep; 2]>,
    landmarker: &Arc<Probe>,
) -> (ScriptedGate, Arc<GateRecord>) {
    let record = GateRecord::new();
    let gate = ScriptedGate {
        verdicts,
        landmarker: Arc::clone(landmarker),
        record: Arc::clone(&record),
        product: MaskReady::new(),
    };
    (gate, record)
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
    /// Kept only to be released on close: a hold scripted on it would
    /// otherwise park the inference thread until the process ends.
    landmarker: Arc<Probe>,
    segmenter: Arc<Probe>,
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
        self.segmenter.release_all();
        self.detector.release_all();
        self.cover.release_all();
        self.landmarker.release_all();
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

    /// Blocks the scripted step's thread until the test opens the gate; no
    /// time ends the wait. A bound here would fire on a slow machine and
    /// hand the product a panic it catches and reacts to, so the test would
    /// run another scenario than the one it scripted. A test whose body
    /// opens a gate binds an [`Opens`] for it, so that the gate is also
    /// opened when the test leaves another way; a test that is stuck before
    /// either is ended by the test runner's timeout.
    pub fn wait(&self) {
        let mut state = self.lock();
        state.1 += 1;
        self.state.1.notify_all();
        drop(
            self.state
                .1
                .wait_while(state, |state| !state.0)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Waits, on the test thread, until something waits at the gate;
    /// bounded by [`GUARD`].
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

/// Opens its gates when dropped. A test that makes a gate only its body
/// opens binds one (`let _opens = Opens::of([gate.clone()]);`) AFTER the
/// rig, harness or pipeline it protects: locals drop in reverse order, so
/// the gates open first and no thread is left waiting at one when the
/// protected value is dropped, also when the body ends early.
#[must_use]
pub struct Opens(Vec<Gate>);

impl Opens {
    pub fn of(gates: impl IntoIterator<Item = Gate>) -> Opens {
        Opens(gates.into_iter().collect())
    }
}

impl Drop for Opens {
    fn drop(&mut self) {
        for gate in &self.0 {
            gate.open();
        }
    }
}

impl Setup {
    /// Starts a loop with the preview on as a real source does: the
    /// virtual camera is made inside `make_camera`, on the output thread,
    /// where `camera` scripts it; only then do its signals and observer go
    /// into [`Feed::made`]. The preview's reader stays in the pipeline.
    pub fn start_loop(self) -> Result<(Pipeline, Feed), StageError> {
        assert_eq!(
            self.frame_wait,
            FrameWait::Real,
            "FrameWait::Quiet is read by Setup::start only"
        );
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
            (self.size, self.whole_frame, self.stamp_kind),
        );
        // The keeper's loops run with the hold off, so this is not built
        // and the gate is not asked.
        let (landmarker, make_landmarker) = self.scripted_landmarker();
        let (gate, _) = scripted_gate(Arc::clone(&self.verdicts), &landmarker);
        let capture = FakeCapture::new();
        let (camera, mut receivers) =
            open_fake(&capture, self.capture_size, NonZeroU8::MIN).unwrap();
        let made: Made = Arc::default();
        let slot = Arc::clone(&made);
        // Before the camera's script moves out of `self`.
        let choice = self.choice();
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
        let segmenter = Probe::new(None);
        let make_segmenter = segmenter_factory(
            &segmenter,
            (Arc::clone(&self.segment), self.multiclass_segment.clone()),
            Arc::clone(&self.segmenter_builds),
        );
        let pipeline = Pipeline::start(
            receivers.remove(0),
            self.size,
            make_camera,
            make_detector,
            make_landmarker,
            make_segmenter,
            choice,
            gate,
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
            landmarker,
            segmenter,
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

/// Closed at the call, so ended at once.
impl garim_capture::Ends for ClosesOnDrop {
    fn end(
        self: Box<Self>,
        haste: garim_capture::Haste,
        now: std::time::Instant,
    ) -> Box<dyn garim_capture::Ending> {
        drop(self);
        garim_capture::Ends::end(Box::new(()), haste, now)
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
    (script, faces, generated): (
        Script<LandmarkStep>,
        Option<Script<[LandmarkStep; 2]>>,
        PointSets,
    ),
    (holds, builds): (Script<bool>, Script<Option<StageError>>),
) -> impl FnMut() -> Result<ScriptedLandmarker, StageError> + Send + use<> {
    let probe = Arc::clone(probe);
    move || {
        let mut build = 0;
        probe.change(|state| {
            build = state.builds;
            state.builds += 1;
        });
        let build = u32::try_from(build).unwrap();
        if holds(build) {
            probe.hold();
        }
        if let Some(error) = builds(build) {
            return Err(error);
        }
        probe.change(|state| state.alive += 1);
        Ok(ScriptedLandmarker {
            script: Arc::clone(&script),
            faces: faces.clone(),
            generated: Arc::clone(&generated),
            probe: Arc::clone(&probe),
            current: None,
        })
    }
}

/// A segmenter step for one input.
#[derive(Clone, Copy, Debug)]
pub enum SegmentStep {
    /// Answer with every probability this value.
    Probabilities(f32),
    Fail(StageError),
    Panic,
    /// Wait until released (one of the probe's holds), then answer 1.0.
    Hold,
    /// Answer [`pattern_for`] of the segmenter's kind: outputs that are
    /// not uniform and differ by kind, so a matte of one kind can be told
    /// from the other's and from a blend of both.
    Pattern,
}

/// The probability [`SegmentStep::Pattern`] writes at index `i` for a
/// segmenter of `kind`: a checkerboard of 1.0 and 0.0 by the plane's
/// column (`i % width`) and row (`i / width`), squares of 16 texels for
/// landscape and 24 for multiclass, ones in the top-left square. Coarse
/// because the matte's shaping fills dips and gaps up to two texels wide
/// and takes one texel off every edge, so that a finer pattern would not
/// survive it; the square sizes differ so that the two kinds' mattes
/// differ. The closing gives the board back unchanged (where
/// two squares of ones meet at a corner the maximum fills the two zeros
/// there, and the minimum empties them again from the zeros beside them);
/// the erosion takes one texel off every inner side of each square of
/// ones and keeps the plane's border rows and columns. Being 0 and 1, the
/// blur and the bounds keep the squares sharp: texel (20, 0), for one, is
/// 0 in the landscape matte and 255 in the multiclass one.
pub fn pattern_for(kind: SegmenterKind, i: usize) -> f32 {
    let square = match kind {
        SegmenterKind::Landscape => 16,
        SegmenterKind::Multiclass => 24,
    };
    let (column, row) = (i % kind.width(), i / kind.width());
    if (column / square + row / square).is_multiple_of(2) {
        1.0
    } else {
        0.0
    }
}

/// One preparation of the multiclass model by the loop's worker
/// ([`Setup::preparation`]), by the preparation's number (from 0).
#[derive(Clone, Copy, Debug)]
pub enum PrepareStep {
    /// A multiclass segmenter, at once.
    Ready,
    /// The preparation fails.
    Fail,
    Panic,
    /// Wait until released (one of the preparation probe's holds), with no
    /// time limit ([`Probe::hold`]), then a segmenter.
    Hold,
    /// Wait until released as `Hold` does, then panic (counted on the
    /// preparation's probe first, [`Probe::wait_panics`]).
    HoldThenPanic,
}

/// The scripted preparation: each call is counted on `probe` (its builds,
/// its holds, and how many ran on a thread other than the worker's,
/// [`Probe::off_worker`]); a segmenter is of the multiclass kind, answers
/// `script`, and reports its runs to `runs` (the segmenter's probe, so a
/// test waits for a frame's run whichever model ran it).
pub fn preparation_factory(
    probe: &Arc<Probe>,
    runs: &Arc<Probe>,
    script: Script<SegmentStep>,
    steps: Script<PrepareStep>,
) -> impl FnMut() -> Result<ScriptedSegmenter, StageError> + Send + use<> {
    let (probe, runs) = (Arc::clone(probe), Arc::clone(runs));
    move || {
        let mut call = 0;
        probe.change(|state| {
            call = state.builds;
            state.builds += 1;
        });
        if std::thread::current().name() != Some("garim-matte-prepare") {
            probe.off_worker.fetch_add(1, Ordering::SeqCst);
        }
        match steps(u32::try_from(call).unwrap()) {
            PrepareStep::Ready => {}
            PrepareStep::Fail => return Err(SEGMENT_FATAL),
            PrepareStep::Panic => panic!("scripted preparation panic"),
            PrepareStep::Hold => probe.hold(),
            PrepareStep::HoldThenPanic => {
                probe.hold();
                probe.change(|state| state.panics += 1);
                panic!("scripted preparation panic after its hold");
            }
        }
        // Counted alive where its drop counts it down: the runs' probe.
        runs.change(|state| state.alive += 1);
        // A preparation that returned a segmenter (`Probe::wait_calls`).
        probe.change(|state| state.calls += 1);
        Ok(ScriptedSegmenter {
            script: Arc::clone(&script),
            probe: Arc::clone(&runs),
            kind: SegmenterKind::Multiclass,
        })
    }
}

/// A segmenter build.
#[derive(Clone, Copy, Debug)]
pub enum SegmentBuild {
    Ok,
    Fail(StageError),
    Panic,
    /// Wait until released (one of the probe's holds), then build.
    Hold,
    /// Wait until released (one of the probe's holds), then panic.
    HoldThenPanic,
}

pub const SEGMENT_RETRY: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Retry,
};

pub const SEGMENT_RESTART: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Restart,
};

pub const SEGMENT_FATAL: StageError = StageError {
    stage: Stage::Segment,
    recovery: Recovery::Fatal,
};

/// A segmenter of one kind that answers its script by the frame number of
/// its input, reading and writing only its kind's leading part of each box.
pub struct ScriptedSegmenter {
    script: Script<SegmentStep>,
    probe: Arc<Probe>,
    kind: SegmenterKind,
}

/// The frame number the harness's tag pixel carries into a landscape
/// segmenter's input: [`input_frame_number_for`] of that kind.
pub fn input_frame_number(input: &[f32]) -> u32 {
    input_frame_number_for(SegmenterKind::Landscape, input)
}

/// The frame number the harness's tag pixel carries into the input of a
/// segmenter of `kind`: `segmenter_input_for` samples frame pixel (0, 0) at
/// model pixel (0, 0), red, green, blue, each over 255 (landscape, `v`) or
/// as `2 v - 1` (multiclass, decoded as `(v + 1) / 2`); the tag
/// `[low, 0xA7, high]` in BGRA reads as red `high`, green `0xA7`, blue
/// `low`. 0 when untagged (a zero input among them).
pub fn input_frame_number_for(kind: SegmenterKind, input: &[f32]) -> u32 {
    let unit = |v: f32| match kind {
        SegmenterKind::Landscape => v,
        SegmenterKind::Multiclass => (v + 1.0) / 2.0,
    };
    let byte = |i: usize| {
        input
            .get(i)
            .map_or(0, |&v| (unit(v) * 255.0).round() as u32)
    };
    if byte(1) == u32::from(TAG) {
        byte(0) << 8 | byte(2)
    } else {
        0
    }
}

impl Segment for ScriptedSegmenter {
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        let n = input_frame_number_for(self.kind, input);
        let step = (self.script)(n);
        if matches!(step, SegmentStep::Hold) {
            self.probe.note_held_frame(n);
        }
        self.probe.enter(n);
        let own = probabilities.len().min(self.kind.len());
        let probabilities = &mut probabilities[..own];
        match step {
            SegmentStep::Probabilities(p) => probabilities.fill(p),
            SegmentStep::Fail(error) => return Err(error),
            SegmentStep::Panic => panic!("scripted segmenter panic on frame {n}"),
            SegmentStep::Hold => {
                self.probe.hold();
                probabilities.fill(1.0);
            }
            SegmentStep::Pattern => {
                for (i, p) in probabilities.iter_mut().enumerate() {
                    *p = pattern_for(self.kind, i);
                }
            }
        }
        Ok(())
    }

    fn kind(&self) -> SegmenterKind {
        self.kind
    }
}

impl Drop for ScriptedSegmenter {
    fn drop(&mut self) {
        self.probe.change(|state| state.alive -= 1);
    }
}

/// A segmenter that reports each run to `probe` as the scripted one does
/// (by its input's frame number, on entry), then runs `inner`; after an
/// answer it sets `out_of_range` if any value is not finite or not in
/// `[0, 1]`.
pub struct ProbedSegmenter<S: Segment> {
    inner: S,
    probe: Arc<Probe>,
    out_of_range: Arc<AtomicBool>,
}

impl<S: Segment> ProbedSegmenter<S> {
    pub fn new(inner: S, probe: Arc<Probe>, out_of_range: Arc<AtomicBool>) -> Self {
        ProbedSegmenter {
            inner,
            probe,
            out_of_range,
        }
    }
}

impl<S: Segment> Segment for ProbedSegmenter<S> {
    fn segment(&mut self, input: &[f32], probabilities: &mut [f32]) -> Result<(), StageError> {
        self.probe.enter(input_frame_number(input));
        self.inner.segment(input, probabilities)?;
        if !probabilities
            .iter()
            .all(|p| p.is_finite() && (0.0..=1.0).contains(p))
        {
            self.out_of_range.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    fn kind(&self) -> SegmenterKind {
        self.inner.kind()
    }
}

/// The scripted segmenter's factory: counts `builds` and `alive` on
/// `probe`; build `k` (from 0) does as `builds(k)` says. Each build is of
/// the kind `choice` names then (recorded on the probe), and answers the
/// first script, or for the multiclass kind the second when given.
pub fn segmenter_factory(
    probe: &Arc<Probe>,
    (script, multiclass): (Script<SegmentStep>, Option<Script<SegmentStep>>),
    builds: Script<SegmentBuild>,
) -> impl FnMut() -> Result<ScriptedSegmenter, StageError> + Send + use<> {
    let probe = Arc::clone(probe);
    move || {
        // The matte thread's factory is landscape-only, as the product's
        // is: a multiclass segmenter comes from the preparation.
        let kind = SegmenterKind::Landscape;
        let mut build = 0;
        probe.change(|state| {
            build = state.builds;
            state.builds += 1;
        });
        if let Some(slot) = probe.segmenter_kinds.get(build as usize) {
            slot.store(segmenter_code(kind), Ordering::SeqCst);
        }
        let script = match (kind, &multiclass) {
            (SegmenterKind::Multiclass, Some(multiclass)) => multiclass,
            _ => &script,
        };
        match builds(u32::try_from(build).unwrap()) {
            SegmentBuild::Ok => {}
            SegmentBuild::Fail(error) => return Err(error),
            SegmentBuild::Panic => panic!("scripted segmenter build panic"),
            SegmentBuild::Hold => probe.hold(),
            SegmentBuild::HoldThenPanic => {
                probe.hold();
                panic!("scripted segmenter build panic after its hold");
            }
        }
        probe.change(|state| {
            state.alive += 1;
            state.built += 1;
        });
        Ok(ScriptedSegmenter {
            script: Arc::clone(script),
            probe: Arc::clone(&probe),
            kind,
        })
    }
}

/// The scripted cover's factory: records each build's mask kind in the
/// probe ([`Probe::built_kinds`]) and, with `stamp_kind`, has the cover
/// stamp that kind on what it draws ([`stamped_kind`]).
fn cover_factory(
    probe: &Arc<Probe>,
    script: Script<CoverStep>,
    builds: Script<Option<StageError>>,
    (size, whole_frame, stamp_kind): (FrameSize, Option<[u8; 4]>, bool),
) -> impl FnMut(RenderSettings) -> Result<ScriptedCover, StageError> + Send + 'static {
    let probe = Arc::clone(probe);
    move |render| {
        let mut build = 0;
        probe.change(|state| {
            build = state.builds;
            state.builds += 1;
        });
        if let Some(slot) = probe.built_kinds.get(build as usize) {
            slot.store(kind_code(render.mask_kind), Ordering::SeqCst);
        }
        if let Some(error) = builds(u32::try_from(build).unwrap()) {
            return Err(error);
        }
        probe.change(|state| state.alive += 1);
        let inner =
            FrameCover::new(size, render, artwork_for(size, whole_frame))?.with_own_mask()?;
        Ok(ScriptedCover {
            inner,
            script: Arc::clone(&script),
            probe: Arc::clone(&probe),
            stamp: stamp_kind.then_some(render.mask_kind),
        })
    }
}

/// The real cover of `size` for `render`, with the harness's artwork and
/// its own settings' mask, as the product's factory builds it.
pub fn real_cover_of(size: FrameSize, render: RenderSettings) -> Result<FrameCover, StageError> {
    FrameCover::new(size, render, artwork())?.with_own_mask()
}

impl Harness {
    pub fn pipeline(&self) -> &Pipeline {
        self.pipeline.as_ref().unwrap()
    }

    /// The status as it is now: not settled after a frame wait (see
    /// [`Harness::next`]).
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

    /// Delivers [`solid_picture`]`(n, value)`, captured at `millis`.
    pub fn deliver_solid(&mut self, n: u32, millis: u64, value: u8) {
        self.set_clock(millis);
        let picture = solid_picture(n, value);
        self.capture
            .as_mut()
            .unwrap()
            .deliver(&picture.picture(), at(millis));
    }

    pub fn fail(&mut self, error: StageError) {
        self.capture.as_mut().unwrap().fail(error);
    }

    /// The next sent frame, waiting for it.
    ///
    /// Returns when the fake camera has the frame. The pipeline's status
    /// counts a frame only after its send returned: before reading the
    /// status, `wait_status` on a field written in that same update.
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
    ///
    /// When none matches, the panic says what happened instead: the loop's
    /// `dropped_pairs` and `capture_timeouts` and the capture's `pool_drops`
    /// before and after the wait, and the kind of each skipped frame
    /// ([`Harness::kind_of`]). A wanted pair that a later pair (a capture
    /// timeout's) replaced in the one-slot hand-off shows as `dropped_pairs`
    /// risen and timeout frames (`none`) in the list; a wanted frame the
    /// capture dropped because its pool was full shows as `pool_drops`. A
    /// rise shows what happened during the wait; what happened before the
    /// call shows only in the values.
    pub fn next_matching(&mut self, wanted: impl Fn(&Sent) -> bool) -> Sent {
        let before = self.counters();
        let mut skipped = Vec::new();
        for _ in 0..40 {
            let sent = self.next();
            if wanted(&sent) {
                return sent;
            }
            skipped.push(self.kind_of(self.cursor - 1, &sent));
        }
        let after = self.counters();
        panic!(
            "no sent frame matched: dropped_pairs {} -> {}, capture_timeouts {} -> {}, pool_drops {} -> {}; skipped: [{}]",
            before[0],
            after[0],
            before[1],
            after[1],
            before[2],
            after[2],
            skipped.join(", ")
        );
    }

    /// The loop's `dropped_pairs` and `capture_timeouts` and the capture's
    /// dropped frames as text, each `?` once the loop was stopped or the
    /// capture closed.
    fn counters(&self) -> [String; 3] {
        let unknown = || "?".to_owned();
        let status = self.pipeline.as_ref().map(Pipeline::status);
        let pool = self.capture.as_ref().map(CaptureCamera::dropped_frames);
        [
            status
                .as_ref()
                .map_or_else(unknown, |status| status.dropped_pairs.to_string()),
            status
                .as_ref()
                .map_or_else(unknown, |status| status.capture_timeouts.to_string()),
            pool.map_or_else(unknown, |drops| drops.to_string()),
        ]
    }

    /// Record `index`, `sent`, in words: the frame number its pixels carry
    /// (`#n`, or `none`), its policy, its fallback if any, and `resent` when
    /// the transport sent it again. Never a pixel value.
    fn kind_of(&self, index: u64, sent: &Sent) -> String {
        let number = frame_number(&sent.bytes).map_or("none".to_owned(), |n| format!("#{n}"));
        let mut kind = format!("{number} {:?}", sent.policy);
        if let Some(fallback) = sent.fallback {
            kind.push_str(&format!(" {fallback:?}"));
        }
        if self.observer.was_resent(index) == Some(true) {
            kind.push_str(" resent");
        }
        kind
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
        self.segmenter.release_all();
        drop(self.capture.take());
        if let Some(pipeline) = self.pipeline.take() {
            pipeline.stop();
        }
    }
}

impl Drop for Harness {
    /// Finishes, then releases a held preparation: `finish` leaves it held,
    /// so a test can stop a loop while its worker is still preparing.
    fn drop(&mut self) {
        self.finish();
        self.preparation.release_all();
    }
}
