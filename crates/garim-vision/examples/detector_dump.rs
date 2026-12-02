// SPDX-License-Identifier: GPL-3.0-or-later
//! Development tool that measures the face detector: it runs the bundled
//! YuNet through `garim_vision::runtime::onnx_runtime` and
//! `YunetDetector::detect`, exactly as the pipeline calls them, over raw
//! BGRA frame files, and prints numbers only: per frame its index, its
//! path as given, the count, and each detection's score and box; with
//! `--track` also the tracker's ids, states and boxes. Ids are numbers of
//! this one run, printed into the developer's output and nowhere else. No
//! pixel and no landmark is printed, and no file is written.
//!
//! The caller exports `ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1`
//! (`.cargo/config.toml` sets them for `cargo run`); this tool sets no
//! environment variable, and the runtime refuses to load without them.
//!
//! Exit status: 0 done; 1 standard output could not be written; 2 usage or
//! set-up (arguments, a frame list, the runtime or the model); 5 the
//! detector stopped the run (its error was not `Retry`).

use std::error::Error;
use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, FaceTrack, Frame, FrameSize, Observation, PixelFormat,
    PixelRect, Recovery, StageError,
};
use garim_vision::runtime::onnx_runtime;
use garim_vision::{Detection, DetectionRule, FaceTracker, YunetDetector};

/// The tool's own score floor, low so that one run serves every threshold
/// of a sweep.
const DEFAULT_MIN_SCORE: f32 = 0.1;

const USAGE: &str =
    "usage: detector_dump --onnxruntime <absolute path> --model <path> --size <W>x<H>
         [--min-score <f32>] [--min-height <f32, fraction of the frame height>]
         [--track (--fps <f64> | --times <file, one time in seconds per frame>)]
         (<frame path>... | --list <file, one frame path per line>)
Frames are raw BGRA, stride 4 x width. One line per frame, tab-separated:
  <index> <path> <count> <score left top right bottom>...
  [T <id D|P<lost microseconds> left top right bottom>...]
or <index> <path> ERR <input/read|input/length|stage/recovery>.
Paths are printed as given; boxes are in frame pixels, half-open (right =
x + width); times are seconds. --track needs an explicit --min-score; run
once per clip with --track (one capture generation per run).";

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
            Failure::Output(error) => writeln!(err, "detector_dump: cannot write output: {error}"),
            Failure::Usage(reason) => writeln!(err, "detector_dump: {reason}\n{USAGE}"),
            Failure::Setup(reason) => writeln!(err, "detector_dump: {reason}"),
            Failure::Stopped(error) => writeln!(
                err,
                "detector_dump: the detector stopped the run: {}",
                FrameFailure::Stage(*error)
            ),
        }
    }
}

/// How frame times are given with `--track`.
#[derive(Debug, PartialEq)]
enum Clock {
    Fps(f64),
    Times(String),
}

/// Where the frame paths come from.
#[derive(Debug, PartialEq)]
enum Frames {
    Paths(Vec<String>),
    List(String),
}

/// One run's arguments, checked.
#[derive(Debug, PartialEq)]
struct Options {
    library: String,
    model: String,
    size: FrameSize,
    rule: DetectionRule,
    /// `Some` exactly when `--track` was given.
    clock: Option<Clock>,
    frames: Frames,
}

/// Why one frame has no detections.
#[derive(Clone, Copy, Debug, PartialEq)]
enum FrameFailure {
    /// The file could not be opened or read.
    Read,
    /// The file's length is not width x height x 4, or `Frame::new` refused it.
    Length,
    /// The detector or the tracker failed.
    Stage(StageError),
}

impl fmt::Display for FrameFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameFailure::Read => f.write_str("input/read"),
            FrameFailure::Length => f.write_str("input/length"),
            FrameFailure::Stage(error) => write!(f, "{:?}/{:?}", error.stage, error.recovery),
        }
    }
}

/// ` <left> <top> <right> <bottom>`, half-open, computed in `i64` so the
/// right and bottom edges cannot overflow.
fn push_box(line: &mut String, rect: PixelRect) {
    let (left, top) = (i64::from(rect.x), i64::from(rect.y));
    let right = left + i64::from(rect.width);
    let bottom = top + i64::from(rect.height);
    // Writing into a `String` cannot fail.
    let _ = write!(line, " {left} {top} {right} {bottom}");
}

/// Starts `line` with `<index>\t<path>\t<count>` and each detection; the
/// score is printed by `{}`, which round-trips an `f32`.
fn push_detections(line: &mut String, index: usize, path: &str, detections: &[Detection]) {
    let _ = write!(line, "{index}\t{path}\t{}", detections.len());
    for detection in detections {
        let _ = write!(line, "\t{}", detection.score());
        push_box(line, detection.rect());
    }
}

/// Starts `line` with `<index>\t<path>\tERR\t<marker>`.
fn push_failure(line: &mut String, index: usize, path: &str, failure: FrameFailure) {
    let _ = write!(line, "{index}\t{path}\tERR\t{failure}");
}

/// Appends `\tT` and each track, or `\tT\tERR\t<stage>/<recovery>`.
fn push_tracks(line: &mut String, tracks: Result<&[FaceTrack], StageError>) {
    line.push_str("\tT");
    let tracks = match tracks {
        Ok(tracks) => tracks,
        Err(error) => {
            let _ = write!(line, "\tERR\t{}", FrameFailure::Stage(error));
            return;
        }
    };
    for track in tracks {
        let _ = write!(line, "\t{} ", track.id().0);
        match track.observation() {
            Observation::Detected(_) => line.push('D'),
            Observation::Predicted { lost_for } => {
                let _ = write!(line, "P{}", lost_for.as_micros());
            }
        }
        push_box(line, track.rect());
    }
}

/// The arguments as given, before they are checked together.
#[derive(Default)]
struct Given {
    library: Option<String>,
    model: Option<String>,
    size: Option<String>,
    min_score: Option<f32>,
    min_height: Option<f32>,
    track: bool,
    fps: Option<f64>,
    times: Option<String>,
    list: Option<String>,
    paths: Vec<String>,
}

/// Stores `value` in `slot`, refusing a flag given twice.
fn once<T>(slot: &mut Option<T>, value: T, flag: &str) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("{flag} is given twice"));
    }
    Ok(())
}

fn parse_number<T: std::str::FromStr>(flag: &str, value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("{flag} needs a number, not {value:?}"))
}

impl Given {
    fn set(&mut self, flag: &str, value: &str) -> Result<(), String> {
        let owned = value.to_owned();
        match flag {
            "--onnxruntime" => once(&mut self.library, owned, flag),
            "--model" => once(&mut self.model, owned, flag),
            "--size" => once(&mut self.size, owned, flag),
            "--min-score" => once(&mut self.min_score, parse_number(flag, value)?, flag),
            "--min-height" => once(&mut self.min_height, parse_number(flag, value)?, flag),
            "--fps" => once(&mut self.fps, parse_number(flag, value)?, flag),
            "--times" => once(&mut self.times, owned, flag),
            "--list" => once(&mut self.list, owned, flag),
            _ => Err(format!("unknown option {flag:?}")),
        }
    }

    /// `Some` exactly when `--track` was given.
    fn clock(&mut self) -> Result<Option<Clock>, String> {
        if !self.track {
            if self.fps.is_some() || self.times.is_some() {
                return Err("--fps and --times need --track".to_owned());
            }
            return Ok(None);
        }
        if self.min_score.is_none() {
            return Err("--track needs an explicit --min-score".to_owned());
        }
        match (self.fps, self.times.take()) {
            (Some(fps), None) if fps.is_finite() && fps > 0.0 => Ok(Some(Clock::Fps(fps))),
            (Some(fps), None) => Err(format!("--fps must be finite and above 0, not {fps}")),
            (None, Some(times)) => Ok(Some(Clock::Times(times))),
            _ => Err("--track needs exactly one of --fps and --times".to_owned()),
        }
    }

    fn frames(&mut self) -> Result<Frames, String> {
        match (self.list.take(), self.paths.is_empty()) {
            (Some(list), true) => Ok(Frames::List(list)),
            (None, false) => {
                self.paths
                    .iter()
                    .try_for_each(|path| check_frame_path(path))?;
                Ok(Frames::Paths(std::mem::take(&mut self.paths)))
            }
            (Some(_), false) => Err("give frame paths or --list, not both".to_owned()),
            (None, true) => Err("no frame given".to_owned()),
        }
    }

    fn finish(mut self) -> Result<Options, String> {
        let missing = |flag: &str| format!("{flag} is required");
        let size = parse_size(self.size.as_deref().ok_or_else(|| missing("--size"))?)?;
        let rule = DetectionRule {
            min_score: self.min_score.unwrap_or(DEFAULT_MIN_SCORE),
            min_height_of_frame: self
                .min_height
                .unwrap_or(DetectionRule::default().min_height_of_frame),
        };
        Ok(Options {
            clock: self.clock()?,
            frames: self.frames()?,
            library: self.library.ok_or_else(|| missing("--onnxruntime"))?,
            model: self.model.ok_or_else(|| missing("--model"))?,
            size,
            rule,
        })
    }
}

/// A path is printed into a tab-separated line, so it may hold no control
/// character (tab, newline, carriage return, U+0085 and the rest) at which
/// a line reader could split it.
fn check_frame_path(path: &str) -> Result<(), String> {
    if path.contains(char::is_control) {
        return Err(format!("a frame path holds a control character: {path:?}"));
    }
    Ok(())
}

/// `<width>x<height>`, of a size the detector accepts.
fn parse_size(word: &str) -> Result<FrameSize, String> {
    let invalid = || format!("--size must be <width>x<height> the detector accepts, not {word:?}");
    let (width, height) = word.split_once('x').ok_or_else(invalid)?;
    let width = width.parse().map_err(|_| invalid())?;
    let height = height.parse().map_err(|_| invalid())?;
    let size = FrameSize::new(width, height).map_err(|_| invalid())?;
    YunetDetector::accepts(size)
        .then_some(size)
        .ok_or_else(invalid)
}

/// The arguments after the program name, checked; no file is read.
fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut given = Given::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--track" => given.track = true,
            flag if flag.starts_with("--") => {
                let value = words
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                given.set(flag, value)?;
            }
            path => given.paths.push(path.to_owned()),
        }
    }
    given.finish()
}

/// `seconds` as a `Duration`, refusing what `Duration` cannot hold.
fn duration_of(seconds: f64) -> Result<Duration, String> {
    Duration::try_from_secs_f64(seconds).map_err(|_| format!("{seconds} is not a frame time"))
}

/// The times of a `--times` file: one decimal number of seconds per line,
/// `count` of them, strictly increasing.
fn parse_times(text: &str, count: usize) -> Result<Vec<Duration>, String> {
    let mut times = Vec::with_capacity(count);
    for line in text.lines() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let time = duration_of(parse_number("--times", line)?)?;
        if times.last().is_some_and(|last| *last >= time) {
            return Err(format!("--times is not strictly increasing at {line}"));
        }
        times.push(time);
    }
    if times.len() != count {
        return Err(format!(
            "--times lists {} times for {count} frames",
            times.len()
        ));
    }
    Ok(times)
}

/// The time of frame `index` at `fps`, for each of `count` frames, each
/// strictly later than the one before: equal times would never age a lost
/// track.
fn times_at_fps(fps: f64, count: usize) -> Result<Vec<Duration>, String> {
    let mut times: Vec<Duration> = Vec::with_capacity(count);
    for index in 0..count {
        let time = duration_of(index as f64 / fps)?;
        if times.last().is_some_and(|last| *last >= time) {
            return Err(format!(
                "--fps {fps} gives frame {index} the same time as the frame before"
            ));
        }
        times.push(time);
    }
    Ok(times)
}

/// The frame paths of a `--list` file's text, one per line, each line
/// without a trailing `\r`; an empty list is refused.
fn paths_of_list(text: &str) -> Result<Vec<String>, String> {
    let paths: Vec<String> = text
        .lines()
        .map(|line| line.strip_suffix('\r').unwrap_or(line).to_owned())
        .collect();
    if paths.is_empty() {
        return Err("no frame given".to_owned());
    }
    paths.iter().try_for_each(|path| check_frame_path(path))?;
    Ok(paths)
}

/// The frame paths, from the arguments or from a `--list` file.
fn frame_paths(frames: &Frames) -> Result<Vec<String>, Failure> {
    let list = match frames {
        Frames::Paths(paths) => return Ok(paths.clone()),
        Frames::List(list) => list,
    };
    let text = std::fs::read_to_string(list)
        .map_err(|error| Failure::Setup(format!("cannot read --list {list}: {error}")))?;
    paths_of_list(&text).map_err(Failure::Usage)
}

/// Each frame's time, computed before the first frame is read. Without
/// `--track` the times are not used and are all zero.
fn frame_times(clock: Option<&Clock>, count: usize) -> Result<Vec<Duration>, Failure> {
    match clock {
        None => Ok(vec![Duration::ZERO; count]),
        Some(Clock::Fps(fps)) => times_at_fps(*fps, count).map_err(Failure::Usage),
        Some(Clock::Times(file)) => {
            let text = std::fs::read_to_string(file)
                .map_err(|error| Failure::Setup(format!("cannot read --times {file}: {error}")))?;
            parse_times(&text, count).map_err(Failure::Usage)
        }
    }
}

/// `error` and each of its sources, joined by `: `.
fn chain(error: &dyn Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let _ = write!(text, ": {cause}");
        source = cause.source();
    }
    text
}

/// Loads the runtime and the model; every failure ends the run with 2.
fn load_detector(options: &Options) -> Result<YunetDetector, Failure> {
    let setup = |error: &dyn Error| Failure::Setup(chain(error));
    let runtime = onnx_runtime(Path::new(&options.library)).map_err(|error| setup(&error))?;
    let model = std::fs::read(&options.model).map_err(|error| {
        Failure::Setup(format!("cannot read --model {}: {error}", options.model))
    })?;
    YunetDetector::new(runtime, &model, options.rule).map_err(|error| setup(&error))
}

/// What every frame of one run shares: the detector, the tracker, and the
/// buffers reused from frame to frame.
struct Dump {
    detector: YunetDetector,
    tracker: Option<FaceTracker>,
    size: FrameSize,
    generation: CaptureGeneration,
    /// Width x height x 4.
    frame_length: u64,
    stride: usize,
    pixels: Vec<u8>,
    line: String,
}

impl Dump {
    fn new(options: &Options, detector: YunetDetector) -> Result<Dump, Failure> {
        let (width, height) = (options.size.width(), options.size.height());
        let too_large = || Failure::Setup("the frame size overflows".to_owned());
        let frame_length = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(too_large)?;
        let stride = usize::try_from(width)
            .ok()
            .and_then(|width| width.checked_mul(4))
            .ok_or_else(too_large)?;
        Ok(Dump {
            detector,
            tracker: options.clock.is_some().then(FaceTracker::new),
            size: options.size,
            generation: CaptureGeneration::next(),
            frame_length,
            stride,
            pixels: Vec::new(),
            line: String::new(),
        })
    }

    /// Reads `path` into the reused buffer, checking its length first and
    /// again after reading.
    fn read(&mut self, path: &str) -> Result<(), FrameFailure> {
        let mut file = File::open(path).map_err(|_| FrameFailure::Read)?;
        let length = file.metadata().map_err(|_| FrameFailure::Read)?.len();
        if length != self.frame_length {
            return Err(FrameFailure::Length);
        }
        self.pixels.clear();
        file.read_to_end(&mut self.pixels)
            .map_err(|_| FrameFailure::Read)?;
        if self.pixels.len() as u64 != self.frame_length {
            return Err(FrameFailure::Length);
        }
        Ok(())
    }

    /// Fills `line` for frame `index`; returns the detector's error when it
    /// stopped the run (anything but `Retry`).
    fn frame(&mut self, index: usize, path: &str, time: Duration) -> Option<StageError> {
        self.line.clear();
        if let Err(failure) = self.read(path) {
            push_failure(&mut self.line, index, path, failure);
            return None;
        }
        let Ok(frame) = Frame::new(
            PixelFormat::Bgra8,
            self.size,
            self.generation,
            index as u64,
            CaptureTime::from_duration(time),
            (&self.pixels[..], self.stride),
        ) else {
            push_failure(&mut self.line, index, path, FrameFailure::Length);
            return None;
        };
        match self.detector.detect(&frame) {
            Err(error) => {
                push_failure(&mut self.line, index, path, FrameFailure::Stage(error));
                (error.recovery != Recovery::Retry).then_some(error)
            }
            Ok(detections) => {
                push_detections(&mut self.line, index, path, detections);
                if let Some(tracker) = &mut self.tracker {
                    push_tracks(&mut self.line, tracker.update(frame.stamp(), detections));
                }
                None
            }
        }
    }
}

fn run(args: &[String], out: &mut impl Write) -> Result<(), Failure> {
    let options = parse_args(args).map_err(Failure::Usage)?;
    let paths = frame_paths(&options.frames)?;
    let times = frame_times(options.clock.as_ref(), paths.len())?;
    let detector = load_detector(&options)?;
    let mut dump = Dump::new(&options, detector)?;
    for (index, (path, time)) in paths.iter().zip(times).enumerate() {
        let stopped = dump.frame(index, path, time);
        writeln!(out, "{}", dump.line)?;
        if let Some(error) = stopped {
            return Err(Failure::Stopped(error));
        }
    }
    Ok(())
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
    // Standard output is flushed in every case; a failed flush is status 1
    // unless the run had already failed.
    let flushed = out.flush();
    match result.and_then(|()| flushed.map_err(Failure::Output)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            // Nothing is left to report a failure to write this to.
            let _ = failure.report(&mut io::stderr().lock());
            ExitCode::from(failure.exit_status())
        }
    }
}

#[cfg(test)]
mod tests {
    use garim_core::{FaceLandmarks, LandmarkPoint, Recovery, Stage, TrackId};

    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    const BASE: &str = "--onnxruntime /ort.dylib --model m.onnx --size 1280x720";

    fn landmarks() -> FaceLandmarks {
        let point = LandmarkPoint { x: 1, y: 1 };
        FaceLandmarks {
            right_eye: point,
            left_eye: point,
            nose_tip: point,
            mouth_right: point,
            mouth_left: point,
        }
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    fn detection(rect: PixelRect, score: f32) -> Detection {
        Detection::new(rect, score, landmarks()).unwrap()
    }

    #[test]
    fn line_prints_count_score_and_half_open_box_for_two_detections() {
        let detections = [
            detection(rect(10, 20, 30, 40), 0.8),
            detection(rect(-5, 0, 10, 12), 0.123_456_79),
        ];
        let mut line = String::new();
        push_detections(&mut line, 3, "a/b.bgra", &detections);
        assert_eq!(
            line,
            "3\ta/b.bgra\t2\t0.8 10 20 40 60\t0.12345679 -5 0 5 12"
        );
    }

    #[test]
    fn line_prints_zero_count_for_no_detection() {
        let mut line = String::new();
        push_detections(&mut line, 0, "x", &[]);
        assert_eq!(line, "0\tx\t0");
    }

    #[test]
    fn line_prints_stage_and_recovery_for_a_detect_error() {
        let mut line = String::new();
        let error = StageError {
            stage: Stage::Detect,
            recovery: Recovery::Retry,
        };
        push_failure(&mut line, 7, "f", FrameFailure::Stage(error));
        assert_eq!(line, "7\tf\tERR\tDetect/Retry");
    }

    #[test]
    fn line_prints_input_markers_distinct_from_detect_errors() {
        let mut read = String::new();
        push_failure(&mut read, 1, "f", FrameFailure::Read);
        let mut length = String::new();
        push_failure(&mut length, 1, "f", FrameFailure::Length);
        assert_eq!(read, "1\tf\tERR\tinput/read");
        assert_eq!(length, "1\tf\tERR\tinput/length");
    }

    #[test]
    fn line_prints_detected_and_predicted_tracks_without_spaces_in_a_field() {
        let lost_for = Duration::from_micros(33_334);
        let tracks = [
            FaceTrack::new(
                TrackId(1),
                rect(10, 20, 30, 40),
                0.9,
                Observation::Detected(landmarks()),
            )
            .unwrap(),
            FaceTrack::new(
                TrackId(2),
                rect(0, 0, 5, 6),
                0.5,
                Observation::Predicted { lost_for },
            )
            .unwrap(),
        ];
        let mut line = String::from("0\tf\t0");
        push_tracks(&mut line, Ok(&tracks));
        assert_eq!(line, "0\tf\t0\tT\t1 D 10 20 40 60\t2 P33334 0 0 5 6");
        for field in line.split('\t').skip(4) {
            assert_eq!(field.split(' ').count(), 6, "{field:?}");
        }
    }

    #[test]
    fn line_prints_track_error_marker() {
        let mut line = String::from("0\tf\t0");
        let error = StageError {
            stage: Stage::Track,
            recovery: Recovery::Retry,
        };
        push_tracks(&mut line, Err(error));
        assert_eq!(line, "0\tf\t0\tT\tERR\tTrack/Retry");
    }

    #[test]
    fn times_list_refuses_equal_or_decreasing_values() {
        assert!(parse_times("0\n0.5\n0.5\n", 3).is_err());
        assert!(parse_times("0\n0.5\n0.4\n", 3).is_err());
        assert!(parse_times("0\n0.5\n", 3).is_err());
        assert!(parse_times("-1\n", 1).is_err());
        assert_eq!(
            parse_times("0\r\n0.5\n", 2),
            Ok(vec![Duration::ZERO, Duration::from_millis(500)])
        );
    }

    #[test]
    fn fps_refuses_zero_negative_and_nan() {
        for fps in ["0", "-30", "NaN", "inf"] {
            let line = format!("{BASE} --min-score 0.3 --track --fps {fps} f");
            assert!(parse_args(&args(&line)).is_err(), "{fps}");
        }
        let line = format!("{BASE} --min-score 0.3 --track --fps 30 f");
        assert_eq!(
            parse_args(&args(&line)).map(|options| options.clock),
            Ok(Some(Clock::Fps(30.0)))
        );
    }

    #[test]
    fn fps_too_small_for_the_frame_count_is_refused() {
        assert!(times_at_fps(1e-300, 2).is_err());
        assert_eq!(
            times_at_fps(2.0, 2),
            Ok(vec![Duration::ZERO, Duration::from_millis(500)])
        );
    }

    #[test]
    fn fps_too_large_for_distinct_times_is_refused() {
        assert!(times_at_fps(1e12, 3).is_err());
    }

    #[test]
    fn a_list_strips_carriage_returns() {
        assert_eq!(
            paths_of_list("a\r\nb\n"),
            Ok(vec!["a".to_owned(), "b".to_owned()])
        );
    }

    #[test]
    fn a_list_line_with_a_tab_is_refused() {
        assert!(paths_of_list("a\tb\n").is_err());
    }

    #[test]
    fn an_empty_list_is_refused() {
        assert_eq!(paths_of_list(""), Err("no frame given".to_owned()));
    }

    #[test]
    fn a_box_at_the_integer_limits_does_not_overflow() {
        let mut line = String::new();
        push_box(&mut line, rect(i32::MAX, i32::MAX, u32::MAX, u32::MAX));
        assert_eq!(line, " 2147483647 2147483647 6442450942 6442450942");
    }

    #[test]
    fn frame_path_with_a_control_character_is_refused() {
        for path in ["a\rb", "a\u{85}b", "a\u{0}b"] {
            let mut words = args(BASE);
            words.push(path.to_owned());
            assert!(parse_args(&words).is_err(), "{path:?}");
            assert!(paths_of_list(path).is_err(), "{path:?}");
        }
    }

    #[test]
    fn frame_path_with_tab_or_newline_is_refused() {
        let paths = vec!["a\tb".to_owned(), "a\nb".to_owned()];
        for path in paths {
            let mut words = args(BASE);
            words.push(path.clone());
            assert!(parse_args(&words).is_err(), "{path:?}");
        }
        let mut words = args(BASE);
        words.push("a b".to_owned());
        assert!(parse_args(&words).is_ok());
    }

    #[test]
    fn track_without_an_explicit_min_score_is_refused() {
        let line = format!("{BASE} --track --fps 30 f");
        assert!(parse_args(&args(&line)).is_err());
        let line = format!("{BASE} --min-score 0.1 --track --fps 30 f");
        assert!(parse_args(&args(&line)).is_ok());
    }
}
