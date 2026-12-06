// SPDX-License-Identifier: GPL-3.0-or-later
//! Development tool that replays a clip through the real pipeline and
//! prints what was sent: `Pipeline::start` with the fake capture
//! (`garim_capture::fake`, whose delivery runs the product's newest-wins
//! hand-off), the product's detector (`yunet_factory`), landmarker
//! (`landmark_factory`), mask-ready gate (`garim_vision::mask_ready`) and
//! cover (`artwork::cover_factory`), the product's limits, and the fake
//! virtual camera (`garim_vcam::fake`). A feeder thread delivers each frame
//! at its recorded time on the capture clock; a reader thread reads each
//! sent frame's record from the fake camera's ring. It prints numbers and
//! fixed words only, to standard output, once the run is over: a header,
//! one row per sent frame (its index, when the reader saw it, its kind, the
//! policy and fallback it was sent under, the clip frame whose picture it
//! shows, that frame's age, whether it came after the last live frame),
//! then totals and a verdict. No pixel, no landmark and no point is
//! printed, no path is printed, and no file is written.
//!
//! Which capture frame a sent frame shows is read from a tag: the clip
//! frame's index, written into the first three pixels of each frame before
//! it is delivered (`tag.rs`), read back only under the policies that keep
//! the camera picture at the corner.
//!
//! The tool forces the health-mask hold on (`RenderSettings::mask_hold`)
//! in its own settings and nowhere else; the product's switch is not this
//! tool's to turn (`UserSettings::pipeline`). Every other setting is the
//! product's default, with `--face-lost` mapped through the product's own
//! `UserSettings::pipeline`.
//!
//! It passes `landmark_factory`, not the product's
//! `landmark_factory_or_none`: a landmark model that cannot be loaded must
//! stop the tool before the run (both factories are called once as a
//! check), not become a run in which the hold never engages.
//!
//! Run it with `--release`: a debug build's cover and conversion are many
//! times slower, so its drops and late frames are the debug build's (the
//! header says which build ran, and warns of a debug one).
//!
//! Frames: one file per frame, raw BGRA, stride 4 x width, at the
//! pipeline's size, 1280x720, as `garim-vision`'s `gate_dump` reads them;
//! the capture crops and never scales, so scale the clip first. From a
//! clip with ffmpeg:
//!
//! ```text
//! mkdir frames
//! ffmpeg -i clip.mov -vf scale=1280:720 -pix_fmt bgra -f image2 \
//!     -c:v rawvideo frames/%06d.bgra
//! ffprobe -v error -select_streams v:0 -show_entries frame=pts_time \
//!     -of csv=p=0 clip.mov > times.txt
//! ls frames/*.bgra > list.txt
//! ```
//!
//! The times file must be strictly increasing, one time in seconds per
//! frame; a clip whose timestamps do not start at 0 is fine. Clips of real
//! people stay outside the repository and are passed by path.
//!
//! The caller exports `ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1`
//! (`.cargo/config.toml` sets them for `cargo run`); this tool sets no
//! environment variable, and the runtime refuses to load without them.
//!
//! Exit status: 0 done; 1 standard output could not be written; 2 usage or
//! set-up (arguments, a frame list, the times, a frame file, the runtime,
//! a model, the artwork or the pipeline's start); 5 a stage stopped the run
//! (a fatal error of the inference or the output side seen during it).

mod args;
mod rows;
mod tag;

use std::fs::File;
use std::io::{self, Read as _, Write};
use std::num::NonZeroU8;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use garim_app::artwork::{self, BundledArtwork};
use garim_app::install::{LANDMARKS_SHA256, YUNET_SHA256};
use garim_app::pipeline::{
    DetectorSource, InferenceState, LandmarkSource, Landmarks, Limits, MaskGate, Pipeline, Preview,
    Readiness, Settings, Status, StatusHandle, landmark_factory, yunet_factory,
};
use garim_app::settings::{FaceLost, UserSettings};
use garim_capture::fake::{FakeCamera as CaptureCamera, FakeCapture, open_fake};
use garim_capture::{ColourRange, Plane, SourcePicture, SourcePlanes, capture_now};
use garim_core::{
    CaptureTime, FaceLostSetting, FaceTrack, Frame, FrameSize, MESH_POINTS, MeshPoint,
    PolicyConfig, Recovery, StageError,
};
use garim_vcam::fake::{FakeCamera as VirtualCamera, SentObserver};
use garim_vision::{DetectionRule, LandmarkCrop, Landmarker};

use args::{HEIGHT, Options, WIDTH};
use rows::{CORNER, Copies, Counts, Feed, Header, Read, Record, Totals, error_words};

const USAGE: &str = "usage: replay_measure --onnxruntime <absolute path> --model <YuNet .onnx>
         --landmarks <face landmarks .onnx> --size 1280x720
         (--fps <f64> | --times <file, one time in seconds per frame>)
         (<frame path>... | --list <file, one frame path per line>)
         [--start-at <clip frame index>] [--face-lost blur|freeze|cover|show]
Frames are raw BGRA, 1280x720, stride 4 x width. Run with --release.
Header lines start with #. One line per sent frame, tab-separated:
  <send> <seen ms> <kind> <policy> <fallback> <tag> <age ms> <trailing|->
<kind> is live, stood, again, kept, solid, whole, neutral, lost or ?;
<tag> is the clip frame shown, - where the policy keeps no camera picture,
? where it cannot be read. Totals and the verdict follow, as # lines.";

/// The product's two limits, as `LIMITS` in `crates/garim-app/src/source.rs`
/// sets them (private there, and marked provisional): a change there is
/// made here too, or the replay measures another loop.
const LIMITS: Limits = Limits {
    capture_timeout: Duration::from_millis(167),
    output_limit: Duration::from_millis(333),
};

/// Sent frames the fake camera keeps for the reader: 3.69 MB each at
/// 1280x720, about 118 MB. A record overwritten before it is read is a row
/// `lost`, and makes the run not valid.
const RING: usize = 32;

/// How long the reader waits for a send before it looks whether the run
/// is over.
const READER_GUARD: Duration = Duration::from_millis(50);

/// What the feeder waits beyond the output limit after its last frame, so
/// the sends that frame leads to are in the rows.
const END_MARGIN: Duration = Duration::from_millis(100);

const FRAME_BYTES: usize = WIDTH as usize * HEIGHT as usize * 4;

/// Why a run stopped; each maps to an exit status.
enum Failure {
    Output(io::Error),
    Usage(String),
    Setup(String),
    Stopped(StageError),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Output(error)
    }
}

impl Failure {
    fn exit_status(&self) -> u8 {
        match self {
            Failure::Output(_) => 1,
            Failure::Usage(_) | Failure::Setup(_) => 2,
            Failure::Stopped(_) => 5,
        }
    }

    fn report(&self, err: &mut impl Write) -> io::Result<()> {
        match self {
            Failure::Output(error) => writeln!(err, "replay_measure: cannot write output: {error}"),
            Failure::Usage(reason) => writeln!(err, "replay_measure: {reason}\n{USAGE}"),
            Failure::Setup(reason) => writeln!(err, "replay_measure: {reason}"),
            Failure::Stopped(error) => writeln!(
                err,
                "replay_measure: a stage stopped the run: {}",
                error_words(*error)
            ),
        }
    }
}

/// Counters shared with the gate and the landmark wrappers: fixed atomics,
/// nothing recorded per frame.
#[derive(Default)]
struct Counters {
    gate_calls: AtomicU64,
    gate_ready: AtomicU64,
    gate_ready_to_start: AtomicU64,
    landmark_entered: AtomicU64,
    landmark_returned: AtomicU64,
    landmark_errors: AtomicU64,
    landmark_builds: AtomicU64,
    landmark_failed_builds: AtomicU64,
}

fn bump(counter: &AtomicU64, by: bool) {
    counter.fetch_add(u64::from(by), Ordering::Relaxed);
}

impl Counters {
    fn snapshot(&self) -> Counts {
        let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        Counts {
            gate_calls: load(&self.gate_calls),
            gate_ready: load(&self.gate_ready),
            gate_ready_to_start: load(&self.gate_ready_to_start),
            landmark_entered: load(&self.landmark_entered),
            landmark_returned: load(&self.landmark_returned),
            landmark_errors: load(&self.landmark_errors),
            landmark_builds: load(&self.landmark_builds),
            landmark_failed_builds: load(&self.landmark_failed_builds),
        }
    }
}

/// The product's gate (its `MaskReady` is crate-private), counting its
/// calls and answers.
struct ReplayGate(Arc<Counters>);

impl MaskGate for ReplayGate {
    fn readiness(
        &self,
        track: &FaceTrack,
        points: &[MeshPoint; MESH_POINTS],
        size: FrameSize,
    ) -> Readiness {
        let readiness = garim_vision::mask_ready(track, points, size);
        bump(&self.0.gate_calls, true);
        bump(&self.0.gate_ready, readiness.ready);
        bump(&self.0.gate_ready_to_start, readiness.ready_to_start);
        readiness
    }
}

/// The real landmarker, counting runs begun, runs returned (the difference
/// is panics) and errors, so a landmark stage that closed mid-run is seen.
struct CountedLandmarker {
    inner: Landmarker,
    counters: Arc<Counters>,
}

impl Landmarks for CountedLandmarker {
    fn landmarks(
        &mut self,
        frame: &Frame<'_>,
        crop: LandmarkCrop,
        out: &mut [MeshPoint; MESH_POINTS],
    ) -> Result<f32, StageError> {
        bump(&self.counters.landmark_entered, true);
        let result = Landmarks::landmarks(&mut self.inner, frame, crop, out);
        bump(&self.counters.landmark_returned, true);
        bump(&self.counters.landmark_errors, result.is_err());
        result
    }

    fn frame_done(&mut self) {
        Landmarks::frame_done(&mut self.inner);
    }
}

/// `landmark_factory`, counting builds and failed builds.
fn counted_landmarks(
    source: LandmarkSource,
    counters: Arc<Counters>,
) -> impl FnMut() -> Result<CountedLandmarker, StageError> + Send + 'static {
    let mut make = landmark_factory(source);
    move || {
        let built = make();
        bump(&counters.landmark_builds, true);
        bump(&counters.landmark_failed_builds, built.is_err());
        built.map(|inner| CountedLandmarker {
            inner,
            counters: Arc::clone(&counters),
        })
    }
}

/// The sources as the product builds them, from the arguments.
fn sources(options: &Options) -> (DetectorSource, LandmarkSource) {
    let runtime_library = PathBuf::from(&options.library);
    let detector = DetectorSource {
        runtime_library: runtime_library.clone(),
        model: PathBuf::from(&options.model),
        model_sha256: YUNET_SHA256,
        rule: DetectionRule::default(),
    };
    let landmarks = LandmarkSource {
        runtime_library,
        model: PathBuf::from(&options.landmarks),
        model_sha256: LANDMARKS_SHA256,
    };
    (detector, landmarks)
}

/// Builds each model once and drops it, so a runtime or a model that does
/// not load stops the tool here rather than making a neutral run.
fn check_models(detector: &DetectorSource, landmarks: &LandmarkSource) -> Result<(), Failure> {
    let failed = |what: &str, error: StageError| {
        Failure::Setup(format!(
            "the {what} could not be built ({}); check --onnxruntime (absolute) and the model",
            error_words(error)
        ))
    };
    yunet_factory(detector.clone())()
        .map(drop)
        .map_err(|error| failed("detector", error))?;
    landmark_factory(landmarks.clone())()
        .map(drop)
        .map_err(|error| failed("landmark model", error))
}

/// The product's settings for `face_lost`, with the health-mask hold forced
/// on: here only, for this measurement; the product's switch stays off
/// until the maintainer turns it (`UserSettings::pipeline`).
fn settings(face_lost: FaceLost, artwork: &BundledArtwork) -> Settings {
    let mut settings = UserSettings {
        face_lost,
        ..UserSettings::default()
    }
    .pipeline(artwork.has_background());
    settings.render.mask_hold = true;
    settings
}

/// The index of the frame to deliver next and how many frames before it
/// are skipped: the newest frame already due at `elapsed`, or `next` when
/// none after it is due. A feeder that fell behind delivers the newest due
/// frame, never a burst. `offsets` is strictly increasing.
fn due(elapsed: Duration, offsets: &[Duration], next: usize) -> (usize, usize) {
    let newest = offsets
        .iter()
        .enumerate()
        .skip(next)
        .take_while(|(_, at)| **at <= elapsed)
        .last()
        .map_or(next, |(index, _)| index);
    (newest, newest - next)
}

/// The fatal error to keep after one status copy: what ends the run with
/// exit 5. A fatal error in this copy replaces `kept`; when the copy holds
/// a fatal inference error (`InferenceState::Failed`) and a fatal output
/// error both, the inference error is kept; a copy with neither keeps
/// `kept`. Errors whose recovery is not `Fatal` are ignored.
fn keep_fatal(
    kept: Option<StageError>,
    inference: InferenceState,
    output: Option<StageError>,
) -> Option<StageError> {
    let fatal = |error: &StageError| error.recovery == Recovery::Fatal;
    let inference = match inference {
        InferenceState::Failed(error) => Some(error),
        _ => None,
    };
    inference.filter(fatal).or(output.filter(fatal)).or(kept)
}

fn since(t0: CaptureTime) -> Duration {
    capture_now().checked_duration_since(t0).unwrap_or_default()
}

/// Reads one frame file into `pixels`, reused; it must hold one frame.
fn read_frame(path: &str, pixels: &mut Vec<u8>) -> Result<(), ()> {
    let mut file = File::open(path).map_err(drop)?;
    pixels.clear();
    file.read_to_end(pixels).map_err(drop)?;
    args::check_frame_length(pixels.len() as u64).map_err(drop)
}

/// Delivers the replayed part of the clip at its times on the capture
/// clock, from `t0`.
struct Feeder {
    camera: CaptureCamera,
    paths: Vec<String>,
    start_at: usize,
    /// Each replayed frame's time after the start frame's.
    offsets: Vec<Duration>,
    size: FrameSize,
    t0: CaptureTime,
}

/// What the feeder hands back: the capture camera (dropping it earlier
/// would close the mailbox and turn the last sends into capture errors),
/// each clip frame's delivery time (nanoseconds since `t0` + 1, 0 never
/// delivered), and its measures.
struct Fed {
    camera: CaptureCamera,
    delivered: Vec<u64>,
    feed: Feed,
}

impl Feeder {
    fn run(mut self) -> Fed {
        let mut delivered = vec![0; self.paths.len()];
        let mut feed = Feed::default();
        let mut pixels = Vec::with_capacity(FRAME_BYTES);
        let period = self.period();
        let mut next = 0;
        while next < self.offsets.len() {
            let (chosen, skipped) = due(since(self.t0), &self.offsets, next);
            feed.skipped += skipped as u64;
            next = chosen + 1;
            let index = self.start_at + chosen;
            let readable = self
                .paths
                .get(index)
                .is_some_and(|path| read_frame(path, &mut pixels).is_ok());
            match u16::try_from(index) {
                Ok(tag) if readable => {
                    tag::write(&mut pixels, tag);
                    let target = self.offsets[chosen];
                    let at = self.deliver(&pixels, target);
                    let late = at.saturating_sub(target);
                    record_delivery(&mut feed, &mut delivered, index, at, late, period);
                }
                _ => feed.unreadable += 1,
            }
        }
        thread::sleep(LIMITS.output_limit + END_MARGIN);
        Fed {
            camera: self.camera,
            delivered,
            feed,
        }
    }

    /// Sleeps until `target` after `t0`, then delivers `pixels` stamped
    /// with the capture clock; returns that stamp's offset from `t0`.
    fn deliver(&mut self, pixels: &[u8], target: Duration) -> Duration {
        thread::sleep(target.saturating_sub(since(self.t0)));
        let picture = SourcePicture {
            size: self.size,
            planes: SourcePlanes::Bgra(Plane {
                bytes: pixels,
                stride: WIDTH as usize * 4,
            }),
            range: ColourRange::Full,
            matrix: None,
        };
        let at = capture_now();
        self.camera.deliver(&picture, at);
        at.checked_duration_since(self.t0).unwrap_or_default()
    }

    /// The mean frame period of the replayed part; lateness beyond it is
    /// counted.
    fn period(&self) -> Option<Duration> {
        let gaps = u32::try_from(self.offsets.len().checked_sub(1)?).ok()?;
        self.offsets.last()?.checked_div(gaps)
    }
}

fn record_delivery(
    feed: &mut Feed,
    delivered: &mut [u64],
    index: usize,
    at: Duration,
    late: Duration,
    period: Option<Duration>,
) {
    if let Some(slot) = delivered.get_mut(index) {
        *slot = u64::try_from(at.as_nanos()).unwrap_or(u64::MAX - 1) + 1;
    }
    feed.delivered += 1;
    feed.late_sum += late;
    feed.late_max = feed.late_max.max(late);
    feed.late_over_period += u64::from(period.is_some_and(|period| late > period));
}

/// Reads each sent frame's record from the fake camera's ring while the
/// run goes on, keeping the small fields and the tag's bytes and dropping
/// the picture at once.
struct Reader {
    observer: SentObserver,
    status: StatusHandle,
    t0: CaptureTime,
    /// Set once `Pipeline::stop` returned: nothing is sent after it.
    stopped: Arc<AtomicBool>,
    capacity: usize,
}

/// What the reader hands back.
struct Readings {
    records: Vec<Record>,
    copies: Copies,
    stopped_by: Option<StageError>,
}

impl Reader {
    fn run(self) -> Readings {
        let mut readings = Readings {
            records: Vec::with_capacity(self.capacity),
            copies: Copies::default(),
            stopped_by: None,
        };
        let mut n = 0;
        loop {
            if self.observer.wait_for(n + 1, READER_GUARD).is_err() {
                if self.stopped.load(Ordering::SeqCst) && self.observer.sent() == n {
                    return readings;
                }
                continue;
            }
            let record = self.take(n, &mut readings.copies);
            readings.records.push(record);
            let status = self.status.status();
            readings.stopped_by = keep_fatal(readings.stopped_by, status.inference, status.output);
            n += 1;
        }
    }

    /// Send `n`, or `None` when the ring overwrote it before this read.
    /// The copy `record` makes is timed: it holds the lock the output
    /// thread sends under, so its length is this tool's disturbance.
    fn take(&self, n: u64, copies: &mut Copies) -> Record {
        let seen_at = since(self.t0);
        let resent = self.observer.was_resent(n)?;
        let began = Instant::now();
        let sent = self.observer.record(n);
        let took = began.elapsed();
        copies.sum += took;
        copies.max = copies.max.max(took);
        let sent = sent?;
        let mut corner = [0; CORNER];
        corner.copy_from_slice(sent.bytes.get(..CORNER)?);
        Some(Read {
            seen_at,
            resent,
            policy: sent.policy,
            fallback: sent.fallback,
            corner,
        })
    }
}

/// The running loop and what the example keeps of it.
struct Started {
    pipeline: Pipeline,
    camera: CaptureCamera,
    observer: SentObserver,
    counters: Arc<Counters>,
    face_lost: FaceLostSetting,
}

/// Opens the fake capture and the fake virtual camera and starts the
/// pipeline with the real models and cover.
fn start(options: &Options, artwork: BundledArtwork) -> Result<Started, Failure> {
    let size = options.size;
    let (detector, landmarks) = sources(options);
    let settings = settings(options.face_lost, &artwork);
    let capture = FakeCapture::new();
    let (camera, receivers) = open_fake(&capture, size, NonZeroU8::MIN).map_err(|error| {
        Failure::Setup(format!(
            "the fake capture did not open ({})",
            error_words(error)
        ))
    })?;
    let receiver = receivers
        .into_iter()
        .next()
        .ok_or_else(|| Failure::Setup("the fake capture gave no receiver".to_owned()))?;
    let virtual_camera = VirtualCamera::new(size)
        .map_err(|_| Failure::Setup("the fake virtual camera could not be made".to_owned()))?
        .with_ring(RING);
    let observer = virtual_camera.observer();
    let counters = Arc::new(Counters::default());
    let pipeline = Pipeline::start(
        receiver,
        size,
        move || Ok(virtual_camera),
        yunet_factory(detector),
        counted_landmarks(landmarks, Arc::clone(&counters)),
        ReplayGate(Arc::clone(&counters)),
        artwork::cover_factory(Ok(artwork), size),
        settings,
        LIMITS,
        PolicyConfig::default(),
        Arc::new(capture_now),
        Preview::On,
    )
    .map_err(|error| {
        Failure::Setup(format!(
            "the pipeline did not start ({})",
            error_words(error)
        ))
    })?;
    Ok(Started {
        pipeline,
        camera,
        observer,
        counters,
        face_lost: settings.face_lost,
    })
}

fn spawn<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<JoinHandle<T>, Failure> {
    thread::Builder::new()
        .name(name.to_owned())
        .spawn(work)
        .map_err(|error| Failure::Setup(format!("cannot start the {name} thread: {error}")))
}

fn join<T>(handle: JoinHandle<T>, name: &str) -> Result<T, Failure> {
    handle
        .join()
        .map_err(|_| Failure::Setup(format!("the {name} thread panicked")))
}

/// What one run measured.
struct Measured {
    readings: Readings,
    delivered: Vec<u64>,
    feed: Feed,
    status: Status,
    ring_overwritten: u64,
    counts: Counts,
    /// The face-lost setting as the product's mapping resolved it.
    face_lost: FaceLostSetting,
}

/// The header, the rows and the totals, as one text written after the run.
fn report(options: &Options, frames: usize, measured: &Measured) -> String {
    let mut text = String::new();
    rows::header(
        &mut text,
        &Header {
            options,
            frames,
            limits: LIMITS,
            face_lost: measured.face_lost,
            debug: cfg!(debug_assertions),
        },
    );
    let records = &measured.readings.records;
    let rows = rows::classify(records, &measured.delivered);
    for (send, (record, row)) in records.iter().zip(&rows).enumerate() {
        text.push_str(&rows::row_line(send, record, row, &measured.delivered));
        text.push('\n');
    }
    rows::totals(
        &mut text,
        &Totals {
            rows: &rows,
            feed: measured.feed,
            status: measured.status,
            ring_overwritten: measured.ring_overwritten,
            copies: measured.readings.copies,
            counts: measured.counts,
            stopped: measured.readings.stopped_by,
        },
    );
    text
}

fn run(args: &[String], out: &mut impl Write) -> Result<(), Failure> {
    let options = args::parse_args(args).map_err(Failure::Usage)?;
    let (paths, times) = args::paths_and_times(&options)?;
    let (detector, landmarks) = sources(&options);
    check_models(&detector, &landmarks)?;
    let start = times[options.start_at];
    let offsets = times[options.start_at..]
        .iter()
        .map(|time| time.saturating_sub(start))
        .collect();
    let frames = paths.len();
    let measured = measure(&options, paths, offsets)?;
    out.write_all(report(&options, frames, &measured).as_bytes())?;
    match measured.readings.stopped_by {
        Some(error) => Err(Failure::Stopped(error)),
        None => Ok(()),
    }
}

/// The arguments after the program name; one that is not UTF-8 is refused.
fn arguments() -> Result<Vec<String>, Failure> {
    std::env::args_os()
        .skip(1)
        .map(|word| {
            word.into_string()
                .map_err(|word| Failure::Usage(format!("an argument is not UTF-8: {word:?}")))
        })
        .collect()
}

fn main() -> ExitCode {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let result = arguments().and_then(|args| run(&args, &mut out));
    let flushed = out.flush();
    let result = match (result, flushed) {
        (Err(failure), _) => Err(failure),
        (Ok(()), flushed) => flushed.map_err(Failure::Output),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            // Nothing is left to report a failure to write this to.
            let _ = failure.report(&mut io::stderr().lock());
            ExitCode::from(failure.exit_status())
        }
    }
}

/// Runs the replay and ends it in an order that leaves no send outside the
/// rows: the feeder's last frame and its margin, the pipeline's stop
/// (nothing is sent after it returns), the reader's drain, and only then
/// the capture camera's drop.
fn measure(
    options: &Options,
    paths: Vec<String>,
    offsets: Vec<Duration>,
) -> Result<Measured, Failure> {
    let artwork = artwork::load().map_err(|error| {
        Failure::Setup(format!(
            "the bundled artwork did not decode ({})",
            error_words(error)
        ))
    })?;
    let started = start(options, artwork)?;
    let status = started.pipeline.status_handle();
    let t0 = capture_now();
    let stopped = Arc::new(AtomicBool::new(false));
    let reader = Reader {
        observer: started.observer.clone(),
        status: status.clone(),
        t0,
        stopped: Arc::clone(&stopped),
        capacity: offsets.len() * 2 + 64,
    };
    let reader = spawn("replay-reader", move || reader.run())?;
    let feeder = Feeder {
        camera: started.camera,
        paths,
        start_at: options.start_at,
        offsets,
        size: options.size,
        t0,
    };
    let fed = join(spawn("replay-feeder", move || feeder.run())?, "feeder")?;
    started.pipeline.stop();
    stopped.store(true, Ordering::SeqCst);
    let mut readings = join(reader, "reader")?;
    let Fed {
        camera,
        delivered,
        feed,
    } = fed;
    drop(camera);
    // A fatal error that came after the last row the reader read is in the
    // final status only; one copy serves both the verdict and the totals.
    let last = status.status();
    readings.stopped_by = keep_fatal(readings.stopped_by, last.inference, last.output);
    Ok(Measured {
        readings,
        delivered,
        feed,
        status: last,
        ring_overwritten: started.observer.overwritten(),
        face_lost: started.face_lost,
        counts: started.counters.snapshot(),
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use garim_app::pipeline::InferenceState;
    use garim_core::{Recovery, Stage, StageError};

    use super::*;

    #[test]
    fn the_feeder_delivers_the_newest_due_frame_and_counts_the_skipped() {
        let ms = Duration::from_millis;
        let offsets = [ms(0), ms(33), ms(66), ms(100), ms(133)];
        assert_eq!(due(ms(0), &offsets, 0), (0, 0));
        assert_eq!(due(ms(10), &offsets, 1), (1, 0));
        assert_eq!(due(ms(40), &offsets, 1), (1, 0));
        assert_eq!(due(ms(105), &offsets, 1), (3, 2));
        assert_eq!(due(ms(500), &offsets, 2), (4, 2));
    }

    #[test]
    fn a_fatal_inference_state_seen_during_the_run_gives_exit_5() {
        let fatal = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        };
        let retry = StageError {
            recovery: Recovery::Retry,
            ..fatal
        };
        let seen = [
            (InferenceState::Running, None),
            (InferenceState::Failed(retry), None),
            (InferenceState::Failed(fatal), None),
            (InferenceState::Stopped, None),
        ];
        let kept = seen.iter().fold(None, |kept, &(state, output)| {
            keep_fatal(kept, state, output)
        });
        assert_eq!(kept, Some(fatal));
        assert_eq!(Failure::Stopped(fatal).exit_status(), 5);
        let only_retries = keep_fatal(None, InferenceState::Failed(retry), Some(retry));
        assert_eq!(only_retries, None);
    }

    #[test]
    fn the_newest_fatal_error_is_kept_and_inference_wins_over_output() {
        let detect = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Fatal,
        };
        let output = StageError {
            stage: Stage::Output,
            ..detect
        };
        let pose = StageError {
            stage: Stage::Pose,
            ..detect
        };
        let newer = keep_fatal(Some(detect), InferenceState::Running, Some(output));
        assert_eq!(newer, Some(output));
        let both = keep_fatal(Some(detect), InferenceState::Failed(pose), Some(output));
        assert_eq!(both, Some(pose));
    }
}
