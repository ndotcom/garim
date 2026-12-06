// SPDX-License-Identifier: GPL-3.0-or-later
//! Development tool that measures the mask-ready gate's two measures on a
//! clip: it runs the product's detector (`YunetDetector`, the default
//! rule), tracker (`FaceTracker`), landmark follower (`LandmarkFollower`
//! with the bundled landmark model) and pose (`face_pose`) as the pipeline
//! calls them, over raw BGRA frame files, and prints numbers only, to
//! standard output: per frame and followed face its index, time, track id,
//! score, box, whether the box touches the frame's edge, the crop's source,
//! the pose's eye distance (`eye_distance_px`), the detector's and the
//! landmarks' eye distances that `five_point_error` divides by
//! (`hooks::eye_distances`), `five_point_error`, `yaw_against_ray`, and the
//! pose's verdict. No pixel, no landmark coordinate and no part of the pose
//! (angles, translation) is printed, and no file is written.
//!
//! It follows up to two tracks a frame: the first two the tracker lists
//! that are confirmed and detected in that frame. The product's loop
//! chooses its targets by the cover policy and skips a face in its dwell,
//! after which the follower starts again from the detection; this tool
//! follows every such track every frame, so frames whose crop source is
//! `D` after the first of a track mark where the two differ.
//!
//! Frames: one file per frame, raw BGRA, stride 4 x width, as
//! `detector_dump` reads them. From a clip with ffmpeg:
//!
//! ```text
//! mkdir frames
//! ffmpeg -i clip.mov -pix_fmt bgra -f image2 -c:v rawvideo frames/%06d.bgra
//! ffprobe -v error -select_streams v:0 -show_entries frame=pts_time \
//!     -of csv=p=0 clip.mov > times.txt
//! ls frames/*.bgra > list.txt
//! ```
//!
//! and `--size` the clip's width and height (`ffprobe -show_streams`).
//! The times file must be strictly increasing, one time in seconds per
//! frame; a clip whose timestamps do not start at 0 is fine.
//!
//! The caller exports `ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1`
//! (`.cargo/config.toml` sets them for `cargo run`); this tool sets no
//! environment variable, and the runtime refuses to load without them.
//!
//! Exit status: 0 done; 1 standard output could not be written; 2 usage or
//! set-up (arguments, a frame list, the times, the runtime or a model); 5 a
//! stage stopped the run (its error was not `Retry`).

use std::fmt::Write as _;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, FaceTrack, Frame, FrameSize, MESH_POINTS, MeshPoint,
    Observation, PixelFormat, Recovery, StageError,
};
use garim_vision::hooks::eye_distances;
use garim_vision::runtime::onnx_runtime;
use garim_vision::{
    CropSource, DetectionRule, FaceTracker, Followed, LandmarkFollower, Landmarker, MAX_FOLLOWED,
    PoseError, YunetDetector, eye_distance_px, face_pose, five_point_error, yaw_against_ray,
};

const USAGE: &str = "usage: gate_dump --onnxruntime <absolute path> --model <YuNet .onnx>
         --landmarks <face landmarks .onnx> --size <W>x<H>
         (--fps <f64> | --times <file, one time in seconds per frame>)
         (<frame path>... | --list <file, one frame path per line>)
Frames are raw BGRA, stride 4 x width. One line per followed face, tab-separated:
  <index> <time> <track id> <score> <left top right bottom> <E|-> <D|T|N>
  <eye distance px> <detector's eye distance px> <landmarks' eye distance px>
  <five-point error> <yaw against the ray, degrees> <pose>
E: the box touches the frame's edge. D, T: landmarks from a crop of the
detection or of the last landmarks; N: not present. <pose> is ok,
non-finite, too-compact or degenerate; a value that does not exist is -.
A frame with no followed face: <index> <time> -.
A frame that failed: <index> <time> ERR <input/read|input/length|stage/recovery>.";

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
            Failure::Output(error) => writeln!(err, "gate_dump: cannot write output: {error}"),
            Failure::Usage(reason) => writeln!(err, "gate_dump: {reason}\n{USAGE}"),
            Failure::Setup(reason) => writeln!(err, "gate_dump: {reason}"),
            Failure::Stopped(error) => writeln!(
                err,
                "gate_dump: a stage stopped the run: {:?}/{:?}",
                error.stage, error.recovery
            ),
        }
    }
}

/// How frame times are given.
#[derive(Debug, PartialEq)]
enum Clock {
    Fps(f64),
    Times(String),
}

/// One run's arguments, checked.
#[derive(Debug, PartialEq)]
struct Options {
    library: String,
    model: String,
    landmarks: String,
    size: FrameSize,
    clock: Clock,
    /// Frame paths given on the command line, or `None` with `list`.
    paths: Vec<String>,
    list: Option<String>,
}

/// Stores `value` in `slot`, refusing a flag given twice.
fn once(slot: &mut Option<String>, value: &str, flag: &str) -> Result<(), String> {
    if slot.replace(value.to_owned()).is_some() {
        return Err(format!("{flag} is given twice"));
    }
    Ok(())
}

/// The arguments after the program name, checked; no file is read.
fn parse_args(args: &[String]) -> Result<Options, String> {
    let [
        mut library,
        mut model,
        mut landmarks,
        mut size,
        mut fps,
        mut times,
        mut list,
    ] = [const { None }; 7];
    let mut paths = Vec::new();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let slot = match word.as_str() {
            "--onnxruntime" => &mut library,
            "--model" => &mut model,
            "--landmarks" => &mut landmarks,
            "--size" => &mut size,
            "--fps" => &mut fps,
            "--times" => &mut times,
            "--list" => &mut list,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag:?}")),
            path => {
                check_frame_path(path)?;
                paths.push(path.to_owned());
                continue;
            }
        };
        let value = words
            .next()
            .ok_or_else(|| format!("{word} needs a value"))?;
        once(slot, value, word)?;
    }
    let missing = |flag: &str| format!("{flag} is required");
    Ok(Options {
        library: library.ok_or_else(|| missing("--onnxruntime"))?,
        model: model.ok_or_else(|| missing("--model"))?,
        landmarks: landmarks.ok_or_else(|| missing("--landmarks"))?,
        size: parse_size(&size.ok_or_else(|| missing("--size"))?)?,
        clock: clock(fps, times)?,
        list: frames(&paths, list)?,
        paths,
    })
}

/// Exactly one of `--fps` (finite, above 0) and `--times`.
fn clock(fps: Option<String>, times: Option<String>) -> Result<Clock, String> {
    match (fps, times) {
        (Some(fps), None) => match fps.parse::<f64>() {
            Ok(fps) if fps.is_finite() && fps > 0.0 => Ok(Clock::Fps(fps)),
            _ => Err(format!("--fps must be a number above 0, not {fps:?}")),
        },
        (None, Some(times)) => Ok(Clock::Times(times)),
        _ => Err("give exactly one of --fps and --times".to_owned()),
    }
}

/// Frame paths or `--list`, not both and not neither.
fn frames(paths: &[String], list: Option<String>) -> Result<Option<String>, String> {
    match (paths.is_empty(), list) {
        (true, Some(list)) => Ok(Some(list)),
        (false, None) => Ok(None),
        (false, Some(_)) => Err("give frame paths or --list, not both".to_owned()),
        (true, None) => Err("no frame given".to_owned()),
    }
}

/// A path holds no control character, so no line reader splits it.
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

/// The frame paths and each frame's time, strictly increasing.
fn paths_and_times(options: &Options) -> Result<(Vec<String>, Vec<Duration>), Failure> {
    let read = |path: &str, what: &str| {
        std::fs::read_to_string(path)
            .map_err(|error| Failure::Setup(format!("cannot read {what} {path}: {error}")))
    };
    let paths = match &options.list {
        None => options.paths.clone(),
        Some(list) => read(list, "--list")?.lines().map(str::to_owned).collect(),
    };
    paths
        .iter()
        .try_for_each(|path| check_frame_path(path))
        .map_err(Failure::Usage)?;
    let seconds: Vec<f64> = match &options.clock {
        Clock::Fps(fps) => (0..paths.len()).map(|n| n as f64 / fps).collect(),
        Clock::Times(file) => read(file, "--times")?
            .lines()
            .map(|line| line.trim().parse::<f64>())
            .collect::<Result<_, _>>()
            .map_err(|_| {
                Failure::Usage(format!("--times {file} holds a line that is not a number"))
            })?,
    };
    let times: Vec<Duration> = seconds
        .iter()
        .map(|s| Duration::try_from_secs_f64(*s))
        .collect::<Result<_, _>>()
        .map_err(|_| Failure::Usage("a frame time is negative or too large".to_owned()))?;
    if paths.is_empty() || times.len() != paths.len() {
        return Err(Failure::Usage(format!(
            "{} frames and {} times",
            paths.len(),
            times.len()
        )));
    }
    if times.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Failure::Usage(
            "the frame times are not strictly increasing".to_owned(),
        ));
    }
    Ok((paths, times))
}

fn pose_error_name(error: PoseError) -> &'static str {
    match error {
        PoseError::NonFiniteLandmark => "non-finite",
        PoseError::TooCompact => "too-compact",
        PoseError::Degenerate => "degenerate",
    }
}

/// Appends `\t-` for `None`, else `\t` and the value (`{}` round-trips).
fn push_value(line: &mut String, value: Option<f32>) {
    match value {
        Some(value) => {
            let _ = write!(line, "\t{value}");
        }
        None => line.push_str("\t-"),
    }
}

/// Appends one followed face's fields: id, score, box, edge, crop source,
/// the pose's eye distance, the detector's and the landmarks' eye
/// distances, five-point error, yaw against the ray, pose.
fn push_face(
    line: &mut String,
    track: &FaceTrack,
    followed: Followed,
    points: &[MeshPoint; MESH_POINTS],
    size: FrameSize,
) {
    let rect = track.rect();
    let (left, top) = (i64::from(rect.x), i64::from(rect.y));
    let (right, bottom) = (left + i64::from(rect.width), top + i64::from(rect.height));
    let edge = left <= 0
        || top <= 0
        || right >= i64::from(size.width())
        || bottom >= i64::from(size.height());
    let edge = if edge { 'E' } else { '-' };
    let source = match followed {
        Followed::Landmarks(CropSource::Detection) => 'D',
        Followed::Landmarks(CropSource::Tracked) => 'T',
        Followed::NotPresent => 'N',
    };
    let _ = write!(
        line,
        "\t{}\t{}\t{left} {top} {right} {bottom}\t{edge}\t{source}",
        track.id().0,
        track.score()
    );
    if followed == Followed::NotPresent {
        line.push_str("\t-\t-\t-\t-\t-\t-");
        return;
    }
    push_value(line, eye_distance_px(points));
    let eyes = eye_distances(track, points);
    push_value(line, eyes.map(|(d_det, _)| d_det));
    push_value(line, eyes.map(|(_, d_lm)| d_lm));
    push_value(line, five_point_error(track, points));
    let pose = face_pose(points, size);
    push_value(line, pose.ok().and_then(|pose| yaw_against_ray(&pose)));
    let _ = write!(line, "\t{}", pose.map_or_else(pose_error_name, |_| "ok"));
}

/// Loads the runtime and both models; every failure ends the run with 2.
fn load(options: &Options) -> Result<(YunetDetector, Landmarker), Failure> {
    let runtime = onnx_runtime(Path::new(&options.library))
        .map_err(|error| Failure::Setup(format!("cannot load ONNX Runtime: {error}")))?;
    let read = |path: &str| {
        std::fs::read(path).map_err(|error| Failure::Setup(format!("cannot read {path}: {error}")))
    };
    let detector = YunetDetector::new(runtime, &read(&options.model)?, DetectionRule::default())
        .map_err(|error| Failure::Setup(format!("the detector: {error}")))?;
    let landmarker = Landmarker::new(runtime, &read(&options.landmarks)?)
        .map_err(|error| Failure::Setup(format!("the landmark model: {error}")))?;
    Ok((detector, landmarker))
}

/// Every stage of one run and the buffers reused from frame to frame.
struct Dump {
    detector: YunetDetector,
    tracker: FaceTracker,
    follower: LandmarkFollower,
    landmarker: Landmarker,
    size: FrameSize,
    generation: CaptureGeneration,
    pixels: Vec<u8>,
    points: [[MeshPoint; MESH_POINTS]; MAX_FOLLOWED],
    line: String,
}

/// Why one frame has no faces printed.
enum FrameFailure {
    Read,
    Length,
    Stage(StageError),
}

impl Dump {
    /// Reads `path` into the reused buffer; its length must be a frame's.
    fn read(&mut self, path: &str) -> Result<(), FrameFailure> {
        let length = u64::from(self.size.width()) * u64::from(self.size.height()) * 4;
        let mut file = File::open(path).map_err(|_| FrameFailure::Read)?;
        self.pixels.clear();
        file.read_to_end(&mut self.pixels)
            .map_err(|_| FrameFailure::Read)?;
        if self.pixels.len() as u64 != length {
            return Err(FrameFailure::Length);
        }
        Ok(())
    }

    /// Fills `line` with frame `index`'s faces; on a failure, forgets every
    /// face (as the pipeline does on a neutral frame) and returns it.
    fn frame(&mut self, index: usize, path: &str, time: Duration) -> Result<(), FrameFailure> {
        let _ = write!(self.line, "{index}\t{}", time.as_secs_f64());
        let outcome = self.read(path).and_then(|()| self.follow(index, time));
        if outcome.is_err() {
            self.follower.clear();
        }
        outcome
    }

    /// The detector, the tracker, the follower and the measures.
    fn follow(&mut self, index: usize, time: Duration) -> Result<(), FrameFailure> {
        let stride = self.size.width() as usize * 4;
        let frame = Frame::new(
            PixelFormat::Bgra8,
            self.size,
            self.generation,
            index as u64,
            CaptureTime::from_duration(time),
            (&self.pixels[..], stride),
        )
        .map_err(|_| FrameFailure::Length)?;
        let detections = self.detector.detect(&frame).map_err(FrameFailure::Stage)?;
        let tracks = self
            .tracker
            .update(frame.stamp(), detections)
            .map_err(FrameFailure::Stage)?;
        let targets: Vec<&FaceTrack> = tracks
            .iter()
            .filter(|t| t.confirmed() && matches!(t.observation(), Observation::Detected(_)))
            .take(MAX_FOLLOWED)
            .collect();
        let landmarker = &mut self.landmarker;
        let results = self.follower.follow(
            frame.stamp(),
            &targets,
            |crop, out| landmarker.landmarks(&frame, crop, out),
            &mut self.points,
        );
        landmarker.frame_done();
        let results = results.map_err(FrameFailure::Stage)?;
        if targets.is_empty() {
            self.line.push_str("\t-");
        }
        for (slot, (track, result)) in targets.iter().zip(results).enumerate() {
            if let (Some(followed), Some(points)) = (result, self.points.get(slot)) {
                if slot > 0 {
                    let _ = write!(self.line, "\n{index}\t{}", time.as_secs_f64());
                }
                push_face(&mut self.line, track, followed, points, self.size);
            }
        }
        Ok(())
    }
}

fn run(args: &[String], out: &mut impl Write) -> Result<(), Failure> {
    let options = parse_args(args).map_err(Failure::Usage)?;
    let (paths, times) = paths_and_times(&options)?;
    let (detector, landmarker) = load(&options)?;
    let zero = MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    let mut dump = Dump {
        detector,
        tracker: FaceTracker::new(),
        follower: LandmarkFollower::new(),
        landmarker,
        size: options.size,
        generation: CaptureGeneration::next(),
        pixels: Vec::new(),
        points: [[zero; MESH_POINTS]; MAX_FOLLOWED],
        line: String::new(),
    };
    for (index, (path, time)) in paths.iter().zip(times).enumerate() {
        dump.line.clear();
        let outcome = dump.frame(index, path, time);
        let stopped = match outcome {
            Ok(()) => None,
            Err(FrameFailure::Read) => Some(("input/read".to_owned(), None)),
            Err(FrameFailure::Length) => Some(("input/length".to_owned(), None)),
            Err(FrameFailure::Stage(error)) => Some((
                format!("{:?}/{:?}", error.stage, error.recovery),
                (error.recovery != Recovery::Retry).then_some(error),
            )),
        };
        if let Some((marker, _)) = &stopped {
            dump.line.clear();
            let _ = write!(dump.line, "{index}\t{}\tERR\t{marker}", time.as_secs_f64());
        }
        writeln!(out, "{}", dump.line)?;
        if let Some((_, Some(error))) = stopped {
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
    use garim_core::{FaceLandmarks, LandmarkPoint, PixelRect, TrackId};

    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    const BASE: &str = "--onnxruntime /ort --model y.onnx --landmarks l.onnx --size 1280x720";

    #[test]
    fn the_arguments_need_the_models_a_clock_and_frames() {
        let options = parse_args(&args(&format!("{BASE} --fps 30 a.bgra b.bgra"))).unwrap();
        assert_eq!(options.clock, Clock::Fps(30.0));
        assert_eq!(options.paths, ["a.bgra", "b.bgra"]);
        assert_eq!(options.landmarks, "l.onnx");
        let listed = parse_args(&args(&format!("{BASE} --times t.txt --list l.txt"))).unwrap();
        assert_eq!(
            (listed.clock, listed.list),
            (Clock::Times("t.txt".into()), Some("l.txt".into()))
        );
        for refused in [
            format!("{BASE} a.bgra"),
            format!("{BASE} --fps 30 --times t.txt a.bgra"),
            format!("{BASE} --fps 0 a.bgra"),
            format!("{BASE} --fps 30"),
            format!("{BASE} --fps 30 --list l.txt a.bgra"),
            "--model y.onnx --size 1280x720 --fps 30 a.bgra".to_owned(),
            format!("{BASE} --fps 30 --size 1280x720 a.bgra"),
            format!("{BASE} --fps 30 --pixels yes a.bgra"),
        ] {
            assert!(parse_args(&args(&refused)).is_err(), "{refused}");
        }
    }

    fn track(rect: PixelRect) -> FaceTrack {
        let p = |x, y| LandmarkPoint { x, y };
        let five = FaceLandmarks {
            right_eye: p(600, 300),
            left_eye: p(680, 300),
            nose_tip: p(640, 350),
            mouth_right: p(610, 400),
            mouth_left: p(670, 400),
        };
        FaceTrack::new(TrackId(7), rect, 0.875, Observation::Detected(five)).unwrap()
    }

    const ZERO: MeshPoint = MeshPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    fn size() -> FrameSize {
        FrameSize::new(1280, 720).unwrap()
    }

    #[test]
    fn a_face_line_holds_the_measures_and_nothing_else() {
        let inside = track(PixelRect {
            x: 540,
            y: 230,
            width: 200,
            height: 250,
        });
        let mut line = String::new();
        push_face(
            &mut line,
            &inside,
            Followed::Landmarks(CropSource::Tracked),
            &[ZERO; MESH_POINTS],
            size(),
        );
        // Zeroed points: the landmarks' eyes are 0 px apart, so no pose is
        // fitted, there is no yaw and no five-point error (its smaller eye
        // distance is under 12 px); the detector's eyes are 80 px apart.
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(
            fields,
            [
                "",
                "7",
                "0.875",
                "540 230 740 480",
                "-",
                "T",
                "0",
                "80",
                "0",
                "-",
                "-",
                "degenerate"
            ]
        );
    }

    /// Points whose eye lists, nose tip and mouth corners sit 5 px from the
    /// detector's points of `track` (3 right, 4 down): every eye distance
    /// is 80 px and the error is 5 / 80.
    #[test]
    fn a_face_line_holds_both_eye_distances_and_the_error() {
        let mut points = [ZERO; MESH_POINTS];
        let at = |x: f32, y: f32| MeshPoint {
            x: x + 3.0,
            y: y + 4.0,
            z: 0.0,
        };
        for i in [33, 133, 160, 159, 158, 144, 145, 153] {
            points[i] = at(600.0, 300.0);
        }
        for i in [263, 362, 387, 386, 385, 373, 374, 380] {
            points[i] = at(680.0, 300.0);
        }
        (points[1], points[61], points[291]) =
            (at(640.0, 350.0), at(610.0, 400.0), at(670.0, 400.0));
        let inside = track(PixelRect {
            x: 540,
            y: 230,
            width: 200,
            height: 250,
        });
        let mut line = String::new();
        push_face(
            &mut line,
            &inside,
            Followed::Landmarks(CropSource::Detection),
            &points,
            size(),
        );
        // The points are on two lines, so no pose is fitted.
        assert_eq!(
            line,
            "\t7\t0.875\t540 230 740 480\t-\tD\t80\t80\t80\t0.0625\t-\tdegenerate"
        );
    }

    #[test]
    fn a_face_without_landmarks_prints_no_measure() {
        let at_edge = track(PixelRect {
            x: 0,
            y: 230,
            width: 200,
            height: 250,
        });
        let mut line = String::new();
        push_face(
            &mut line,
            &at_edge,
            Followed::NotPresent,
            &[ZERO; MESH_POINTS],
            size(),
        );
        assert_eq!(line, "\t7\t0.875\t0 230 200 480\tE\tN\t-\t-\t-\t-\t-\t-");
    }

    #[test]
    fn the_pose_errors_have_their_names() {
        let names = [
            PoseError::NonFiniteLandmark,
            PoseError::TooCompact,
            PoseError::Degenerate,
        ]
        .map(pose_error_name);
        assert_eq!(names, ["non-finite", "too-compact", "degenerate"]);
    }
}
