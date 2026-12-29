// SPDX-License-Identifier: GPL-3.0-or-later
//! `fake_video --face picture`: one still picture, fed as the camera's
//! frames into the product's own loop (`Pipeline::start`) with the real
//! face detector, landmark model and mask gate, the landscape segmenter
//! and the real cover, behind the real window. Only the two cameras are
//! fakes: the capture end delivers the still, and the virtual camera sends
//! to no other application (the window shows the loop's preview).
//!
//! In its own file because `fake_video.rs` is the harness-driven demo and
//! this is a second source beside it, with its own tests.

use std::ffi::OsStr;
use std::io::{self, BufRead, Seek};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use std::num::NonZeroU8;
use std::sync::OnceLock;

use garim_app::artwork::{BundledArtwork, cover_factory};
use garim_app::install::{LANDMARKS_SHA256, SEGMENTER_SHA256, YUNET_SHA256};
use garim_app::keeper::{LoopSignals, LoopSource, Started};
use garim_app::pipeline::{
    Clock, DetectorSource, LandmarkSource, Limits, MaskReady, Pipeline, Preview, SegmenterChoice,
    SegmenterSource, Settings, landmark_factory, landscape_factory, segmenter_factory_or_none,
    yunet_factory,
};
use garim_capture::fake::{FakeCamera as CaptureCamera, FakeCapture, open_fake};
use garim_capture::{ColourRange, FrameReceiver, Plane, SourcePicture, SourcePlanes};
use garim_core::{
    CaptureErrorKind, CaptureTime, FrameSize, PolicyConfig, Recovery, Stage, StageError,
};
use garim_vcam::fake::{FakeCamera as VirtualCamera, SentObserver};
use garim_vcam::{ReaderCount, SessionState, Signals, VirtualCamera as _};
use garim_vision::{DetectionRule, SegmenterKind};

/// The product's two limits, as `LIMITS` in `src/source.rs` sets them
/// (private there): the binary runs the product's loop unchanged.
pub const LIMITS: Limits = Limits {
    capture_timeout: Duration::from_millis(167),
    output_limit: Duration::from_millis(333),
};

/// The three model sources, as the product builds them.
#[derive(Clone)]
pub struct Models {
    detector: DetectorSource,
    landmarks: LandmarkSource,
    segmenter: SegmenterSource,
}

impl Models {
    /// The sources over `runtime` (the ONNX Runtime library, absolute) and
    /// the three model files, each checked against the bundled file's
    /// SHA-256 when it is built.
    pub fn new(runtime: &Path, detector: PathBuf, landmarks: PathBuf, segmenter: PathBuf) -> Self {
        Models {
            detector: DetectorSource {
                runtime_library: runtime.to_path_buf(),
                model: detector,
                model_sha256: YUNET_SHA256,
                rule: DetectionRule::default(),
            },
            landmarks: LandmarkSource {
                runtime_library: runtime.to_path_buf(),
                model: landmarks,
                model_sha256: LANDMARKS_SHA256,
            },
            segmenter: SegmenterSource {
                runtime_library: runtime.to_path_buf(),
                model: segmenter,
                model_sha256: SEGMENTER_SHA256,
            },
        }
    }

    /// Builds each model once and drops it, so a runtime or a model that
    /// does not load is refused before the window opens rather than seen
    /// as a neutral preview. Fixed words and the stage's error; no path.
    pub fn check(&self) -> Result<(), String> {
        let failed = |what: &str, error: StageError| {
            format!(
                "the {what} could not be built ({error}); check --onnxruntime (an absolute path) \
                 and the model files"
            )
        };
        yunet_factory(self.detector.clone())()
            .map(drop)
            .map_err(|error| failed("face detector", error))?;
        landmark_factory(self.landmarks.clone())()
            .map(drop)
            .map_err(|error| failed("landmark model", error))?;
        segmenter_factory_or_none(Some(self.segmenter.clone()))()
            .map(drop)
            .map_err(|error| failed("background model", error))
    }
}

/// The still's width: the product's capture width (`source.rs`'s `WIDTH`,
/// private there; a test holds the two equal).
pub const WIDTH: u32 = 1280;
/// The still's height: the product's capture height (`source.rs`'s
/// `HEIGHT`, private there; a test holds the two equal).
pub const HEIGHT: u32 = 720;

/// A bundled model file, found from this crate's directory at compile
/// time: a binary moved elsewhere must name its models.
pub fn bundled(dir: &str, file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models")
        .join(dir)
        .join(file)
}

/// The still decoded from a PNG into BGRA bytes, `WIDTH` by `HEIGHT`,
/// alpha 255. Refused with fixed words unless it is exactly that size in
/// 8-bit RGB or RGBA.
/// Interlaced files are accepted (the decoder de-interlaces). Alpha is
/// dropped because the capture path writes 0xFF there for every camera
/// frame, so the sent frame's uncovered pixels equal these bytes. The
/// size and kind are checked before the picture's buffer is allocated.
pub fn decode_still(reader: impl BufRead + Seek) -> Result<Vec<u8>, &'static str> {
    const NOT_PNG: &str = "the picture is not a readable PNG file";
    let mut reader = png::Decoder::new(reader).read_info().map_err(|_| NOT_PNG)?;
    let (width, height) = (reader.info().width, reader.info().height);
    if (width, height) != (WIDTH, HEIGHT) {
        return Err("the picture must be 1280 x 720 pixels");
    }
    let channels = match reader.output_color_type() {
        (png::ColorType::Rgb, png::BitDepth::Eight) => 3,
        (png::ColorType::Rgba, png::BitDepth::Eight) => 4,
        _ => return Err("the picture must be 8-bit RGB or RGBA"),
    };
    let mut decoded = vec![0; reader.output_buffer_size().ok_or(NOT_PNG)?];
    let frame = reader.next_frame(&mut decoded).map_err(|_| NOT_PNG)?;
    let pixels = decoded.get(..frame.buffer_size()).ok_or(NOT_PNG)?;
    Ok(pixels
        .chunks_exact(channels)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 0xFF])
        .collect())
}

/// The PNG at `path`, decoded as [`decode_still`] does; fixed words, an
/// unreadable file by its error's kind only.
pub fn read_still(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("the picture could not be opened ({:?})", error.kind()))?;
    decode_still(io::BufReader::new(file)).map_err(str::to_owned)
}

/// Whether ONNX Runtime's two switches are both exactly `1`: the
/// factories load no runtime otherwise, and the example sets no variable
/// itself (`.cargo/config.toml` sets both under `cargo run`).
pub fn ort_switches_ok(telemetry: Option<&OsStr>, unit_tests: Option<&OsStr>) -> bool {
    let one = Some(OsStr::new("1"));
    telemetry == one && unit_tests == one
}

/// The capture end of one loop: its camera while the loop may read it,
/// `None` once closed (dropping the camera closes the capture).
type CameraSlot = Arc<Mutex<Option<CaptureCamera>>>;

/// Delivers `frame` (BGRA, `size`) stamped `stamp` to the camera in
/// `camera`; `false` when the slot is empty, the capture closed. A lock
/// poisoned by a panic is taken as it is, so a later drop never panics.
/// The delivery never blocks: the hand-off drops a frame when no slot is
/// free.
fn feed_once(
    camera: &Mutex<Option<CaptureCamera>>,
    frame: &[u8],
    size: FrameSize,
    stamp: CaptureTime,
) -> bool {
    let mut slot = camera.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(camera) = slot.as_mut() else {
        return false;
    };
    let picture = SourcePicture {
        size,
        planes: SourcePlanes::Bgra(Plane {
            bytes: frame,
            stride: size.width() as usize * 4,
        }),
        range: ColourRange::Full,
        matrix: None,
    };
    camera.deliver(&picture, stamp);
    true
}

/// Starts the thread that feeds `frame` into `camera` every `tick`,
/// stamped by `clock`, until the capture closes or the returned sender
/// sends or is dropped (only a timeout of the wait goes on).
fn spawn_feeder(
    camera: CameraSlot,
    frame: Arc<Vec<u8>>,
    size: FrameSize,
    tick: Duration,
    clock: Clock,
) -> io::Result<(mpsc::Sender<()>, JoinHandle<()>)> {
    let (stop, stopped) = mpsc::channel();
    let feeder = thread::Builder::new()
        .name("fake-video-still".to_owned())
        .spawn(move || {
            while feed_once(&camera, &frame, size, clock()) {
                if !matches!(stopped.recv_timeout(tick), Err(RecvTimeoutError::Timeout)) {
                    break;
                }
            }
        })?;
    Ok((stop, feeder))
}

/// The camera handle a started loop's keeper holds: dropping it stops
/// the feeder, closes the capture and waits for the feeder to end, which
/// it does at once (it waits on the stop channel, not a sleep).
pub struct Feed {
    stop: Option<mpsc::Sender<()>>,
    camera: CameraSlot,
    feeder: Option<JoinHandle<()>>,
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        *self.camera.lock().unwrap_or_else(PoisonError::into_inner) = None;
        // A feeder that panicked must not panic this drop: its result is
        // dropped.
        if let Some(feeder) = self.feeder.take() {
            let _ = feeder.join();
        }
    }
}

/// Closed at the call, so ended at once.
impl garim_capture::Ends for Feed {
    fn end(
        self: Box<Self>,
        haste: garim_capture::Haste,
        now: std::time::Instant,
    ) -> Box<dyn garim_capture::Ending> {
        drop(self);
        garim_capture::Ends::end(Box::new(()), haste, now)
    }
}

/// How the still reaches the capture.
pub enum Pace {
    /// A feeder thread per loop, one frame every tick.
    Paced(Duration),
    /// No thread: the test delivers each frame ([`PictureSource::deliver`]).
    #[cfg(test)]
    ByHand,
}

/// What a loop's virtual camera hands back once the output thread made
/// it: its signals and its observer.
type Made = Arc<OnceLock<(Signals, SentObserver)>>;

/// The still as the window's camera: each start does what the product's
/// `Source::start` does, with the two fake cameras in place of the real
/// ones.
pub struct PictureSource {
    /// BGRA, exactly `size`.
    frame: Arc<Vec<u8>>,
    size: FrameSize,
    models: Models,
    /// One decoded artwork for every loop: its background slot is the
    /// window's.
    artwork: BundledArtwork,
    limits: Limits,
    clock: Clock,
    /// Sent frames the virtual camera keeps.
    ring: usize,
    pace: Pace,
    /// The last loop's camera handle-outs and capture, for a test.
    #[cfg(test)]
    made: Made,
    #[cfg(test)]
    by_hand: Option<CameraSlot>,
}

impl PictureSource {
    /// A source that feeds `frame` (BGRA, exactly `size`) to every loop it
    /// starts, over `models` and one `artwork`, under `limits` and `clock`,
    /// its virtual camera keeping `ring` sent frames, the frames delivered
    /// as `pace` says. Never fails; a start's failures are `start`'s.
    #[expect(
        clippy::too_many_arguments,
        reason = "each part goes to its own place in the loop; a struct would only rename them"
    )]
    pub fn new(
        frame: Arc<Vec<u8>>,
        size: FrameSize,
        models: Models,
        artwork: BundledArtwork,
        limits: Limits,
        clock: Clock,
        ring: usize,
        pace: Pace,
    ) -> Self {
        PictureSource {
            frame,
            size,
            models,
            artwork,
            limits,
            clock,
            ring,
            pace,
            #[cfg(test)]
            made: Arc::default(),
            #[cfg(test)]
            by_hand: None,
        }
    }

    /// The feeder for a started loop's `camera`, or with [`Pace::ByHand`]
    /// none; the returned handle closes the capture when dropped.
    fn feed(&mut self, camera: CameraSlot) -> Result<Feed, StageError> {
        let feeder = match self.pace {
            Pace::Paced(tick) => {
                let frame = Arc::clone(&self.frame);
                let clock = Arc::clone(&self.clock);
                let spawned = spawn_feeder(Arc::clone(&camera), frame, self.size, tick, clock);
                Some(spawned.map_err(|_| FEEDER_FAILED)?)
            }
            #[cfg(test)]
            Pace::ByHand => {
                self.by_hand = Some(Arc::clone(&camera));
                None
            }
        };
        let (stop, feeder) = feeder.unzip();
        Ok(Feed {
            stop,
            camera,
            feeder,
        })
    }
}

/// The feeder thread could not be spawned.
const FEEDER_FAILED: StageError = StageError::capture(CaptureErrorKind::Other);

/// The fake virtual camera could not be made.
const CAMERA_FAILED: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};

impl LoopSource for PictureSource {
    /// Every call opens a new fake capture and starts a new loop; the
    /// feeder starts only after the loop did, so a failed start leaves
    /// none. On any error what was opened is closed before returning: the
    /// capture's slot is dropped (and so a loop that started stops).
    fn start(&mut self, settings: Settings) -> Result<Started, StageError> {
        let (camera, receiver) = open_capture(self.size)?;
        let made: Made = Arc::default();
        #[cfg(test)]
        {
            self.made = Arc::clone(&made);
        }
        let pipeline = Pipeline::start(
            receiver,
            self.size,
            camera_maker(self.size, self.ring, Arc::clone(&made)),
            yunet_factory(self.models.detector.clone()),
            landmark_factory(self.models.landmarks.clone()),
            landscape_factory(Some(self.models.segmenter.clone())),
            // The landscape model: what the product runs on Windows and
            // Linux, and on macOS when the multiclass model is absent; on
            // macOS the product otherwise uses the multiclass model, so a
            // composite made here can differ from a Mac user's. The
            // multiclass model is not used because preparing it writes a
            // cache: nothing is prepared and nothing written here.
            Arc::new(SegmenterChoice::new(SegmenterKind::Landscape)),
            MaskReady::new(),
            cover_factory(Ok(self.artwork.clone()), self.size),
            settings,
            self.limits,
            PolicyConfig::default(),
            Arc::clone(&self.clock),
            Preview::On,
        )?;
        let feed = self.feed(camera)?;
        Ok(Started {
            camera: Box::new(feed),
            pipeline,
            signals: Arc::new(MadeSignals(made)),
            reopen: None,
            reopening: None,
        })
    }
}

/// A new fake capture opened at `size`, in a slot, with its one receiver.
fn open_capture(size: FrameSize) -> Result<(CameraSlot, FrameReceiver), StageError> {
    let (camera, receivers) = open_fake(&FakeCapture::new(), size, NonZeroU8::MIN)?;
    let receiver = receivers
        .into_iter()
        .next()
        .ok_or(StageError::capture(CaptureErrorKind::Other))?;
    Ok((Arc::new(Mutex::new(Some(camera))), receiver))
}

/// Makes the loop's fake virtual camera on the output thread, keeping
/// `ring` sent frames, and fills `made`.
fn camera_maker(
    size: FrameSize,
    ring: usize,
    made: Made,
) -> impl FnOnce() -> Result<VirtualCamera, StageError> + Send + 'static {
    move || {
        let camera = VirtualCamera::new(size)
            .map_err(|_| CAMERA_FAILED)?
            .with_ring(ring);
        // One loop, one call: the slot is empty here.
        let _ = made.set((camera.signals(), camera.observer()));
        Ok(camera)
    }
}

/// The loop's signals: until the output thread made the camera,
/// `Unknown` readers, `NotStarted` and no keeping (the trait's contract).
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

#[cfg(test)]
impl PictureSource {
    /// Delivers the still stamped `stamp` to the last started loop;
    /// `false` when none was started or its capture closed.
    fn deliver(&self, stamp: CaptureTime) -> bool {
        self.by_hand
            .as_ref()
            .is_some_and(|camera| feed_once(camera, &self.frame, self.size, stamp))
    }

    /// The last started loop's observer, once its camera was made.
    fn observer(&self) -> Option<SentObserver> {
        self.made.get().map(|(_, observer)| observer.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_app::settings::UserSettings;
    use garim_core::{CoverMargin, PolicyOutput};
    use garim_vcam::fake::Sent;
    use std::fs::File;
    use std::io::{BufReader, Cursor};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A small size: the feeder does not care, and the fake capture takes
    /// any size it is asked.
    fn small() -> FrameSize {
        FrameSize::new(128, 72).unwrap()
    }

    /// A fake capture camera opened at `size`, in a slot, with its
    /// receiver (kept so the capture stays open).
    fn opened(size: FrameSize) -> (CameraSlot, Vec<garim_capture::FrameReceiver>) {
        let (camera, receivers) = open_fake(&FakeCapture::new(), size, NonZeroU8::MIN).unwrap();
        (Arc::new(Mutex::new(Some(camera))), receivers)
    }

    fn at_zero() -> Clock {
        Arc::new(|| CaptureTime::from_duration(Duration::ZERO))
    }

    /// The real feeder with a tick of an hour: after the drop returns, the
    /// thread has ended (it held the only other clone of the frame) and
    /// the capture is closed; the same when the stop channel is dropped
    /// rather than sent on. No sleep: the join is the wait.
    #[test]
    fn each_start_opens_its_own_feed_and_the_drop_ends_it() {
        let size = small();
        let frame = Arc::new(vec![0x40; 128 * 72 * 4]);
        let (camera, _receivers) = opened(size);
        assert!(feed_once(&camera, &frame, size, at_zero()()));
        let hour = Duration::from_secs(3600);
        let (stop, feeder) = spawn_feeder(
            Arc::clone(&camera),
            Arc::clone(&frame),
            size,
            hour,
            at_zero(),
        )
        .unwrap();
        let feed = Feed {
            stop: Some(stop),
            camera: Arc::clone(&camera),
            feeder: Some(feeder),
        };
        drop(feed);
        assert!(
            !feed_once(&camera, &frame, size, at_zero()()),
            "the capture is open"
        );
        assert_eq!(Arc::strong_count(&frame), 1, "the feeder still runs");
        // A dropped sender ends the feeder too; the slot is the drop's to
        // empty, so this camera stays open.
        let (camera, _receivers) = opened(size);
        let (stop, feeder) = spawn_feeder(
            Arc::clone(&camera),
            Arc::clone(&frame),
            size,
            hour,
            at_zero(),
        )
        .unwrap();
        drop(stop);
        feeder.join().unwrap();
        assert_eq!(Arc::strong_count(&frame), 1);
        assert!(feed_once(&camera, &frame, size, at_zero()()));
    }

    /// The drawn face (a synthetic render of MediaPipe's canonical face,
    /// garim-vision's landmark fixture; no person) and its landmarks.
    const FRONTAL: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../garim-vision/tests/fixtures/landmarks/frontal"
    );

    /// A ceiling: the first covered frame is expected within a few.
    const N: u64 = 30;

    /// Far above the test's limits and a debug build's model run; reached
    /// only by a hung loop.
    const GUARD: Duration = Duration::from_secs(40);

    /// The test's limits: both far above a debug build's model run, so a
    /// slow frame is not turned neutral, in the order `Pipeline::start`
    /// demands.
    const TEST_LIMITS: Limits = Limits {
        capture_timeout: Duration::from_secs(10),
        output_limit: Duration::from_secs(20),
    };

    /// Columns left and right of these lie outside a `Generous` region
    /// (the box grown by 0.3 of its width on each side: half-width 0.8 W)
    /// of any box at most 410 px wide centred near x 640: the fixture's
    /// own crop is 410 px wide and YuNet's box is narrower.
    const BAND_LEFT: usize = 312;
    const BAND_RIGHT: usize = 968;

    /// The pixels, in whole frame pixels, of the fixture's landmarks 1
    /// (the nose tip), 61 and 291 (the mouth's corners).
    fn landmark_pixels() -> Vec<(usize, usize)> {
        let text = std::fs::read_to_string(format!("{FRONTAL}.txt")).unwrap();
        let points: Vec<&str> = text
            .lines()
            .filter(|line| !(line.starts_with('#') || line.starts_with("size")))
            .filter(|line| !line.starts_with("crop"))
            .collect();
        [1, 61, 291]
            .iter()
            .map(|&k| {
                let mut xy = points[k].split(' ').map(|v| v.parse::<f64>().unwrap());
                let (x, y) = (xy.next().unwrap(), xy.next().unwrap());
                (
                    (x * f64::from(WIDTH)) as usize,
                    (y * f64::from(HEIGHT)) as usize,
                )
            })
            .collect()
    }

    /// The source over the fixture with the real models, its frames
    /// delivered by hand, and the clock the test advances: the stamp of
    /// the last frame delivered.
    fn drawn_face_source() -> (PictureSource, Arc<AtomicU64>) {
        let Some(library) = std::env::var_os("GARIM_ONNXRUNTIME_TEST_LIBRARY") else {
            panic!("GARIM_ONNXRUNTIME_TEST_LIBRARY is not set");
        };
        let file = File::open(format!("{FRONTAL}.png")).unwrap();
        let frame = Arc::new(decode_still(BufReader::new(file)).unwrap());
        let models = Models::new(
            Path::new(&library),
            bundled("yunet", garim_app::install::YUNET_FILE),
            bundled(
                "face_landmarks_detector",
                garim_app::install::LANDMARKS_FILE,
            ),
            bundled(
                "selfie_segmenter_landscape",
                garim_app::install::SEGMENTER_FILE,
            ),
        );
        let millis = Arc::new(AtomicU64::new(0));
        let reading = Arc::clone(&millis);
        let clock: Clock = Arc::new(move || {
            CaptureTime::from_duration(Duration::from_millis(reading.load(Ordering::SeqCst)))
        });
        let size = FrameSize::new(WIDTH, HEIGHT).unwrap();
        let artwork = garim_app::artwork::load().unwrap();
        // Room for every frame sent between two reads.
        let ring = 8;
        let source = PictureSource::new(
            frame,
            size,
            models,
            artwork,
            TEST_LIMITS,
            clock,
            ring,
            Pace::ByHand,
        );
        (source, millis)
    }

    /// Waits for a send after `before` frames were sent; the observer is
    /// there once the first frame was sent.
    fn after_a_send(
        source: &PictureSource,
        pipeline: &Pipeline,
        before: u64,
    ) -> Result<SentObserver, String> {
        if let Some(observer) = source.observer() {
            let waited = observer.wait_for(before + 1, GUARD);
            return waited.map(|()| observer).map_err(|error| error.to_string());
        }
        pipeline
            .wait_for_status(|status| status.sent > 0, GUARD, 100_000)
            .ok_or("no frame was sent")?;
        source.observer().ok_or_else(|| "no camera".to_owned())
    }

    /// Delivers the still, one frame after each send, until a frame sent
    /// (not sent again) is `Covered` with no fallback; that frame and its
    /// number among the deliveries. Its error names the last policy seen.
    fn first_covered(
        source: &PictureSource,
        pipeline: &Pipeline,
        millis: &AtomicU64,
    ) -> Result<(u64, Sent), String> {
        let (mut read, mut last) = (0, None);
        for n in 1..=N {
            let stamp = millis.fetch_add(33, Ordering::SeqCst) + 33;
            let before = source.observer().map_or(0, |observer| observer.sent());
            assert!(source.deliver(CaptureTime::from_duration(Duration::from_millis(stamp))));
            let observer = after_a_send(source, pipeline, before)?;
            let sent = observer.sent();
            for k in read..sent {
                let Some(frame) = observer.record(k) else {
                    continue;
                };
                if observer.was_resent(k) != Some(false) {
                    continue;
                }
                if frame.policy == PolicyOutput::Covered && frame.fallback.is_none() {
                    return Ok((n, frame));
                }
                last = Some((frame.policy, frame.fallback));
            }
            read = sent;
        }
        Err(format!(
            "no covered frame within {N}: the detector did not find the drawn face, or frames \
             were neutral; last {last:?}"
        ))
    }

    /// Stops a started loop as the keeper would, the capture first, so the
    /// loop's read of it ends at once.
    fn stop(started: Started) {
        let Started {
            camera, pipeline, ..
        } = started;
        drop(camera);
        drop(pipeline);
    }

    /// The real loop on the drawn face, under 마스크 with the `Generous`
    /// margin and no background effect: a frame is sent `Covered`, the
    /// pixels at the nose tip and the mouth's corners differ from the
    /// camera's, and every pixel of the bands left and right of the face is
    /// the camera's, byte for byte (the output is BGRA at the input's size
    /// and nothing outside a cover region is converted). After that loop
    /// is stopped, a second `start` delivers and covers again (this is
    /// `start` after a drop, not the keeper's hide-and-show path).
    ///
    /// What it does not prove: that a mask rather than a blur was drawn
    /// (the mask gate on a drawn face in the loop is not measured here);
    /// the mask on a photograph is checked by eye in the pictures.
    #[test]
    fn the_drawn_face_is_covered_and_the_rest_of_the_picture_is_the_cameras() {
        let (mut source, millis) = drawn_face_source();
        let input = Arc::clone(&source.frame);
        let user = UserSettings {
            margin: CoverMargin::Generous,
            ..UserSettings::default()
        };
        let settings = user.pipeline(false);
        let started = source.start(settings).unwrap();
        let (n, covered) = first_covered(&source, &started.pipeline, &millis).unwrap();
        assert_eq!(
            covered.bytes.len(),
            input.len(),
            "covered frame {n}: layout"
        );
        let row = WIDTH as usize * 4;
        for (y, (sent, camera)) in covered
            .bytes
            .chunks_exact(row)
            .zip(input.chunks_exact(row))
            .enumerate()
        {
            let band = |x: usize| !(BAND_LEFT..=BAND_RIGHT).contains(&x);
            let differs = (0..WIDTH as usize)
                .filter(|&x| band(x))
                .any(|x| sent[4 * x..4 * x + 4] != camera[4 * x..4 * x + 4]);
            assert!(!differs, "covered frame {n}: the band changed in row {y}");
        }
        for (k, (x, y)) in landmark_pixels().into_iter().enumerate() {
            let at = 4 * (y * WIDTH as usize + x);
            let same = covered.bytes[at..at + 4] == input[at..at + 4];
            assert!(!same, "covered frame {n}: landmark {k} is the camera's");
        }
        stop(started);
        let again = source.start(user.pipeline(false)).unwrap();
        let second = first_covered(&source, &again.pipeline, &millis);
        assert!(second.is_ok(), "the second start: {second:?}");
        stop(again);
    }

    /// A PNG of `width` by `height` in `colour` and `depth`, made here,
    /// its samples from `sample`.
    fn png_bytes(
        width: u32,
        height: u32,
        colour: png::ColorType,
        depth: png::BitDepth,
        sample: impl Fn(usize) -> u8,
    ) -> Cursor<Vec<u8>> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(colour);
        encoder.set_depth(depth);
        let channels = colour.samples();
        let bytes_per = if depth == png::BitDepth::Sixteen {
            2
        } else {
            1
        };
        let length = width as usize * height as usize * channels * bytes_per;
        let data: Vec<u8> = (0..length).map(sample).collect();
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&data).unwrap();
        writer.finish().unwrap();
        Cursor::new(out)
    }

    #[test]
    fn a_picture_of_another_size_or_depth_is_refused() {
        use png::{BitDepth, ColorType};
        let refused = [
            png_bytes(WIDTH - 1, HEIGHT, ColorType::Rgb, BitDepth::Eight, |_| 0),
            png_bytes(WIDTH, HEIGHT + 1, ColorType::Rgb, BitDepth::Eight, |_| 0),
            png_bytes(WIDTH, HEIGHT, ColorType::Rgb, BitDepth::Sixteen, |_| 0),
            png_bytes(WIDTH, HEIGHT, ColorType::Grayscale, BitDepth::Eight, |_| 0),
            Cursor::new(b"not a png".to_vec()),
        ];
        for (k, picture) in refused.into_iter().enumerate() {
            assert!(decode_still(picture).is_err(), "case {k}");
        }
        let rgb = png_bytes(WIDTH, HEIGHT, ColorType::Rgb, BitDepth::Eight, |k| {
            (k % 251) as u8
        });
        let bgra = decode_still(rgb).unwrap();
        assert_eq!(bgra.len(), (WIDTH * HEIGHT * 4) as usize);
        // Pixel 0 is samples 0, 1, 2; pixel 100 samples 300, 301, 302.
        assert_eq!(bgra[..4], [2, 1, 0, 0xFF]);
        let at = |k: usize| (k % 251) as u8;
        assert_eq!(bgra[400..404], [at(302), at(301), at(300), 0xFF]);
        // Alpha is written as 255 for RGBA too, as the capture path does.
        let rgba = png_bytes(WIDTH, HEIGHT, ColorType::Rgba, BitDepth::Eight, |k| {
            if k % 4 == 3 { 0 } else { 9 }
        });
        let bgra = decode_still(rgba).unwrap();
        assert!(
            bgra.as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [9, 9, 9, 0xFF])
        );
    }

    /// The copies here of the product's private `LIMITS`, `WIDTH` and
    /// `HEIGHT` (`src/source.rs`) are held to the product's text, so a
    /// change there fails here rather than leaving the still on another
    /// loop.
    #[test]
    fn the_still_runs_the_products_limits_and_size() {
        let text = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/source.rs"));
        let bare: String = text
            .replace("\r\n", "\n")
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let needles = [
            "constWIDTH:u32=1280;",
            "constHEIGHT:u32=720;",
            "constLIMITS:Limits=Limits{capture_timeout:Duration::from_millis(167),\
             output_limit:Duration::from_millis(333),};",
        ];
        for needle in needles {
            assert!(bare.contains(needle), "source.rs no longer holds {needle}");
        }
        assert_eq!((WIDTH, HEIGHT), (1280, 720));
        assert_eq!(LIMITS.capture_timeout, Duration::from_millis(167));
        assert_eq!(LIMITS.output_limit, Duration::from_millis(333));
    }

    #[test]
    fn the_runtime_switches_must_both_be_one() {
        let one = Some(OsStr::new("1"));
        let zero = Some(OsStr::new("0"));
        assert!(!ort_switches_ok(None, None));
        assert!(!ort_switches_ok(one, None));
        assert!(!ort_switches_ok(None, one));
        assert!(!ort_switches_ok(one, zero));
        assert!(!ort_switches_ok(Some(OsStr::new("1 ")), one));
        assert!(ort_switches_ok(one, one));
    }
}
