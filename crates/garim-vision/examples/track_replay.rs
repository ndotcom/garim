// SPDX-License-Identifier: GPL-3.0-or-later
//! Development tool that replays a `detector_dump` file (its lines without
//! `--track`) through the product's tracker (`FaceTracker::update`) and
//! cover policy (`CoverPolicy::update`) as the pipeline's inference stage
//! calls them, so their behaviour can be measured on recorded or edited
//! detection streams without a camera, a model or ONNX Runtime. It prints
//! numbers only: per frame its index, its capture time, the tracks (each
//! with its confirmed flag, `C` or `U`) and the policy's output and
//! regions. Ids are numbers of this one run. No pixel and no landmark is
//! read or printed, and no file is written.
//!
//! The settings are the product's defaults: `DetectionRule::default()`'s
//! score floor (the dump's own floor is usually lower), `PolicyConfig`,
//! `CoverMargin`, `FaceLostSetting` by `Default`, `PersonSignal::Unknown`.
//! The dump's boxes are already clamped to the frame, so the rule's height
//! floor, which the detector checks before clamping, is not applied again.
//! A dump detection under that score floor is dropped before the tracker
//! sees it, as the detector would drop it.
//!
//! Times must be strictly increasing (`--times` and `--fps` alike); a run
//! with two equal or falling times is refused. So the tool cannot replay
//! frames with equal stamps, which the tracker and the policy themselves
//! accept.
//!
//! Exit status: 0 done; 1 standard output could not be written; 2 usage or
//! input (arguments, the dump, the times).

use std::fmt::Write as _;
use std::io::{self, Write};
use std::process::ExitCode;
use std::time::Duration;

use garim_core::{
    CaptureGeneration, CaptureTime, CoverMargin, CoverPlan, CoverPolicy, Covering, FaceLandmarks,
    FaceLostSetting, FaceTrack, FrameBuffer, FrameSize, LandmarkPoint, Observation, PersonSignal,
    PixelFormat, PixelRect, PolicyConfig, PolicyInput, Recovery, Stage, StageError,
};
use garim_vision::{Detection, DetectionRule, FaceTracker};

const USAGE: &str = "usage: track_replay --size <W>x<H> (--fps <f64> | --times <file, one time in seconds per line>) <dump>
The dump is detector_dump's output without --track: per line
  <index> <path> <count> <score left top right bottom>...
or <index> <path> ERR <marker>; every ERR line is a Detect/Retry error.
One line per dump line, tab-separated:
  <index> <capture time microseconds> T <id D|P<lost microseconds> left top right bottom C|U>...
  R <policy output> <id|- D|L left top right bottom>...
with T ERR <stage/recovery> in place of the tracks when there are none.
The n-th dump line gets the n-th time. Boxes are half-open (right = x + width).
C is a track the tracker has confirmed, U one it has not.
In R, D is a region with this frame's detection, L a held or remembered one.";

/// What the pipeline hands the policy when detection fails; `detector_dump`
/// writes a line with `ERR` for every frame whose detection did not succeed.
const DETECT_ERROR: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Retry,
};

/// Why a run stopped; each maps to an exit status.
enum Failure {
    Output(io::Error),
    Usage(String),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Failure::Output(error)
    }
}

/// How frame times are given.
#[derive(Debug, PartialEq)]
enum Clock {
    Fps(f64),
    Times(String),
}

#[derive(Debug, PartialEq)]
struct Options {
    size: FrameSize,
    clock: Clock,
    dump: String,
}

/// One line of the dump: its index and its detections, or `None` for `ERR`.
#[derive(Debug, PartialEq)]
struct DumpLine {
    index: u64,
    detections: Option<Vec<Detection>>,
}

fn parse_number<T: std::str::FromStr>(what: &str, value: &str) -> Result<T, String> {
    value
        .parse()
        .map_err(|_| format!("{what} needs a number, not {value:?}"))
}

/// Stores `value` in `slot`, refusing a flag given twice.
fn once<T>(slot: &mut Option<T>, value: T, flag: &str) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("{flag} is given twice"));
    }
    Ok(())
}

fn parse_size(word: &str) -> Result<FrameSize, String> {
    let invalid = || format!("--size must be <width>x<height>, not {word:?}");
    let (width, height) = word.split_once('x').ok_or_else(invalid)?;
    let width = width.parse().map_err(|_| invalid())?;
    let height = height.parse().map_err(|_| invalid())?;
    FrameSize::new(width, height).map_err(|_| invalid())
}

/// The arguments after the program name, checked; no file is read.
fn parse_args(args: &[String]) -> Result<Options, String> {
    let (mut size, mut fps, mut times, mut dump) = (None, None, None, None);
    let mut words = args.iter();
    while let Some(word) = words.next() {
        if !word.starts_with("--") {
            once(&mut dump, word.clone(), "the dump")?;
            continue;
        }
        let value = words
            .next()
            .ok_or_else(|| format!("{word} needs a value"))?;
        match word.as_str() {
            "--size" => once(&mut size, parse_size(value)?, word)?,
            "--fps" => once(&mut fps, parse_number::<f64>(word, value)?, word)?,
            "--times" => once(&mut times, value.clone(), word)?,
            _ => return Err(format!("unknown option {word:?}")),
        }
    }
    let clock = match (fps, times) {
        (Some(fps), None) if fps.is_finite() && fps > 0.0 => Clock::Fps(fps),
        (Some(fps), None) => return Err(format!("--fps must be finite and above 0, not {fps}")),
        (None, Some(times)) => Clock::Times(times),
        _ => return Err("give exactly one of --fps and --times".to_owned()),
    };
    Ok(Options {
        size: size.ok_or("--size is required")?,
        clock,
        dump: dump.ok_or("no dump given")?,
    })
}

/// `seconds` as a `Duration`, refusing what `Duration` cannot hold.
fn duration_of(seconds: f64) -> Result<Duration, String> {
    Duration::try_from_secs_f64(seconds).map_err(|_| format!("{seconds} is not a frame time"))
}

/// The times of a `--times` file: one decimal number of seconds per line,
/// `count` of them, strictly increasing, as `detector_dump` reads them.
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
            "--times lists {} times for {count} lines",
            times.len()
        ));
    }
    Ok(times)
}

/// Line `n`'s time at `fps`, strictly increasing: equal times would never
/// age a lost track.
fn times_at_fps(fps: f64, count: usize) -> Result<Vec<Duration>, String> {
    let mut times: Vec<Duration> = Vec::with_capacity(count);
    for n in 0..count {
        let time = duration_of(n as f64 / fps)?;
        if times.last().is_some_and(|last| *last >= time) {
            return Err(format!(
                "--fps {fps} gives line {n} the same time as the line before"
            ));
        }
        times.push(time);
    }
    Ok(times)
}

/// Landmarks at the box's centre: the tracker and policy need some, and
/// the dump has none, by design.
fn centre_landmarks(rect: PixelRect) -> FaceLandmarks {
    let centre = |start: i32, length: u32| {
        let middle = i64::from(start) + i64::from(length) / 2;
        i32::try_from(middle).unwrap_or(i32::MAX)
    };
    let point = LandmarkPoint {
        x: centre(rect.x, rect.width),
        y: centre(rect.y, rect.height),
    };
    FaceLandmarks {
        right_eye: point,
        left_eye: point,
        nose_tip: point,
        mouth_right: point,
        mouth_left: point,
    }
}

/// `<score> <left> <top> <right> <bottom>`, half-open, as one detection.
fn parse_detection(field: &str) -> Result<Detection, String> {
    let invalid = || format!("not a detection: {field:?}");
    let words: Vec<&str> = field.split(' ').collect();
    let [score, left, top, right, bottom] = words[..] else {
        return Err(invalid());
    };
    let score: f32 = score.parse().map_err(|_| invalid())?;
    let edge = |word: &str| word.parse::<i64>().map_err(|_| invalid());
    let (left, top, right, bottom) = (edge(left)?, edge(top)?, edge(right)?, edge(bottom)?);
    let rect = PixelRect {
        x: i32::try_from(left).map_err(|_| invalid())?,
        y: i32::try_from(top).map_err(|_| invalid())?,
        width: u32::try_from(right - left).map_err(|_| invalid())?,
        height: u32::try_from(bottom - top).map_err(|_| invalid())?,
    };
    Detection::new(rect, score, centre_landmarks(rect)).ok_or_else(invalid)
}

/// One dump line, keeping the detections that `rule`'s score floor passes
/// (the detector drops a box with `score < min_score`).
fn parse_line(text: &str, rule: DetectionRule) -> Result<DumpLine, String> {
    let fields: Vec<&str> = text.split('\t').collect();
    let [index, _path, count, rest @ ..] = &fields[..] else {
        return Err(format!("too few fields in {text:?}"));
    };
    let index = parse_number("the index", index)?;
    if *count == "ERR" {
        return match rest {
            [_marker] => Ok(DumpLine {
                index,
                detections: None,
            }),
            _ => Err(format!("an ERR line needs one marker: {text:?}")),
        };
    }
    let count: usize = parse_number("the count", count)?;
    if rest.len() != count {
        return Err(format!(
            "count {count} but {} detections in {text:?}",
            rest.len()
        ));
    }
    let detections = rest
        .iter()
        .map(|field| parse_detection(field))
        .filter(|detection| {
            detection
                .as_ref()
                .map_or(true, |d| d.score() >= rule.min_score)
        })
        .collect::<Result<_, _>>()?;
    Ok(DumpLine {
        index,
        detections: Some(detections),
    })
}

/// ` <left> <top> <right> <bottom>`, half-open, computed in `i64`.
fn push_box(line: &mut String, rect: PixelRect) {
    let (left, top) = (i64::from(rect.x), i64::from(rect.y));
    let right = left + i64::from(rect.width);
    let bottom = top + i64::from(rect.height);
    // Writing into a `String` cannot fail.
    let _ = write!(line, " {left} {top} {right} {bottom}");
}

/// Appends `\tT` and each track with its confirmed flag (`C`, else `U`),
/// or `\tT\tERR\t<stage>/<recovery>`.
fn push_tracks(line: &mut String, tracks: Result<&[FaceTrack], StageError>) {
    line.push_str("\tT");
    let tracks = match tracks {
        Ok(tracks) => tracks,
        Err(error) => {
            let _ = write!(line, "\tERR\t{:?}/{:?}", error.stage, error.recovery);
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
        line.push_str(if track.confirmed() { " C" } else { " U" });
    }
}

/// Appends `\tR\t<output>` and each region of `plan`: its track id or `-`,
/// `D` when it carries this frame's detection (landmarks), else `L`, and
/// its box.
fn push_plan(line: &mut String, plan: &CoverPlan) {
    let _ = write!(line, "\tR\t{:?}", plan.policy());
    for region in plan.regions() {
        match region.track() {
            Some(id) => {
                let _ = write!(line, "\t{} ", id.0);
            }
            None => line.push_str("\t- "),
        }
        line.push(if region.landmarks().is_some() {
            'D'
        } else {
            'L'
        });
        push_box(line, region.rect());
    }
}

/// The tracker, the policy and what every frame of one run shares.
struct Replay {
    tracker: FaceTracker,
    policy: CoverPolicy,
    config: PolicyConfig,
    plan: CoverPlan,
    /// Never read: it only stamps frames, one generation for the run.
    camera: FrameBuffer,
    generation: CaptureGeneration,
    line: String,
}

impl Replay {
    fn new(size: FrameSize) -> Result<Replay, String> {
        let camera = FrameBuffer::new(PixelFormat::Bgra8, size)
            .map_err(|error| format!("--size cannot hold a frame: {error}"))?;
        Ok(Replay {
            tracker: FaceTracker::new(),
            policy: CoverPolicy::new(),
            config: PolicyConfig::default(),
            plan: CoverPlan::with_capacity(CoverPolicy::MAX_REGIONS),
            camera,
            generation: CaptureGeneration::next(),
            line: String::new(),
        })
    }

    /// Fills `line` for the `sequence`-th dump line at `time`. As in the
    /// pipeline's inference stage, an `ERR` line reaches the policy as a
    /// detect error and the tracker is not called for it.
    fn frame(&mut self, sequence: u64, dump: &DumpLine, time: Duration) {
        let stamp = self
            .camera
            .frame(self.generation, sequence, CaptureTime::from_duration(time))
            .stamp();
        // MEASURING (issue #38): the previous frame's L regions (held or
        // remembered) are the places where a low detection is reported.
        let places: Vec<PixelRect> = self
            .plan
            .regions()
            .iter()
            .filter(|region| region.landmarks().is_none())
            .map(|region| region.rect())
            .collect();
        self.tracker.set_places(&places);
        let inference = match &dump.detections {
            Some(detections) => self.tracker.update(stamp, detections),
            None => Err(DETECT_ERROR),
        };
        self.line.clear();
        let _ = write!(self.line, "{}\t{}", dump.index, time.as_micros());
        push_tracks(&mut self.line, inference);
        let input = PolicyInput {
            stamp,
            inference,
            person: PersonSignal::Unknown,
            face_lost: FaceLostSetting::default(),
            margin: CoverMargin::default(),
            covering: Covering::On,
        };
        self.policy.update(&input, &self.config, &mut self.plan);
        push_plan(&mut self.line, &self.plan);
        // MEASURING (issue #38): tentatives alive, per line, on standard error.
        let _ = writeln!(
            io::stderr().lock(),
            "{}\t{}",
            dump.index,
            self.tracker.tentatives()
        );
    }
}

fn frame_times(clock: &Clock, count: usize) -> Result<Vec<Duration>, String> {
    match clock {
        Clock::Fps(fps) => times_at_fps(*fps, count),
        Clock::Times(file) => {
            let text = std::fs::read_to_string(file)
                .map_err(|error| format!("cannot read --times {file}: {error}"))?;
            parse_times(&text, count)
        }
    }
}

fn read_dump(path: &str) -> Result<Vec<DumpLine>, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("cannot read {path}: {error}"))?;
    let rule = DetectionRule::default();
    text.lines()
        .enumerate()
        .map(|(n, line)| {
            let line = line.strip_suffix('\r').unwrap_or(line);
            parse_line(line, rule).map_err(|reason| format!("{path} line {}: {reason}", n + 1))
        })
        .collect()
}

fn run(args: &[String], out: &mut impl Write) -> Result<(), Failure> {
    let options = parse_args(args).map_err(Failure::Usage)?;
    let dump = read_dump(&options.dump).map_err(Failure::Usage)?;
    let times = frame_times(&options.clock, dump.len()).map_err(Failure::Usage)?;
    let mut replay = Replay::new(options.size).map_err(Failure::Usage)?;
    for (sequence, (line, time)) in (0u64..).zip(dump.iter().zip(times)) {
        replay.frame(sequence, line, time);
        writeln!(out, "{}", replay.line)?;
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
    let (status, message) = match result.and_then(|()| flushed.map_err(Failure::Output)) {
        Ok(()) => return ExitCode::SUCCESS,
        Err(Failure::Output(error)) => (1, format!("cannot write output: {error}")),
        Err(Failure::Usage(reason)) => (2, format!("{reason}\n{USAGE}")),
    };
    // Nothing is left to report a failure to write this to.
    let _ = writeln!(io::stderr().lock(), "track_replay: {message}");
    ExitCode::from(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    fn replay() -> Replay {
        Replay::new(FrameSize::new(1280, 720).unwrap()).unwrap()
    }

    fn line(text: &str) -> DumpLine {
        parse_line(text, DetectionRule::default()).unwrap()
    }

    #[test]
    fn a_dump_line_gives_its_detections() {
        let dump =
            line("4\tf/4.bgra\t3\t0.9132107 539 317 731 569\t0.21 634 2 1250 350\t0.3 -5 0 5 12");
        assert_eq!(dump.index, 4);
        let detections = dump.detections.unwrap();
        // The 0.21 box is under the product's score floor; 0.3 is on it.
        let found: Vec<(f32, PixelRect)> =
            detections.iter().map(|d| (d.score(), d.rect())).collect();
        assert_eq!(
            found,
            [
                (
                    0.913_210_7,
                    PixelRect {
                        x: 539,
                        y: 317,
                        width: 192,
                        height: 252
                    }
                ),
                (
                    0.3,
                    PixelRect {
                        x: -5,
                        y: 0,
                        width: 10,
                        height: 12
                    }
                ),
            ]
        );
        assert_eq!(line("0\tf\t0").detections, Some(Vec::new()));
    }

    #[test]
    fn a_malformed_dump_line_is_refused() {
        let rule = DetectionRule::default();
        for text in [
            "0\tf\t2\t0.9 1 2 3 4",
            "0\tf\t1\t0.9 1 2 3",
            "0\tf\t1\t0.9 5 2 3 4",
            "0\tf\t1\t0.9 1 2 1 4",
            "0\tf\t1\t1.5 1 2 3 4",
            "0\tf\tERR",
            "0\tf\t0\tT",
            "x\tf\t0",
        ] {
            assert!(parse_line(text, rule).is_err(), "{text:?}");
        }
    }

    #[test]
    fn an_err_line_is_a_detect_error() {
        let dump = line("1\tf\tERR\tinput/read");
        assert_eq!(dump.detections, None);
        let mut replay = replay();
        replay.frame(0, &line("0\tf\t1\t0.9 100 100 200 200"), Duration::ZERO);
        replay.frame(1, &dump, Duration::from_millis(100));
        assert_eq!(replay.line, "1\t100000\tT\tERR\tDetect/Retry\tR\tNeutral");
        // A capture time earlier than the tracker's last frame is a tracker
        // error, so this line shows the tracker never saw the ERR line's.
        replay.frame(
            2,
            &line("2\tf\t1\t0.9 100 100 200 200"),
            Duration::from_millis(50),
        );
        assert!(
            replay
                .line
                .starts_with("2\t50000\tT\t1 D 100 100 200 200 U\tR\t"),
            "{}",
            replay.line
        );
    }

    #[test]
    fn a_frame_line_prints_tracks_with_their_flag_and_the_plans_regions() {
        let mut replay = replay();
        let both = line("0\tf\t2\t0.9 100 100 200 200\t0.8 600 100 700 200");
        replay.frame(0, &both, Duration::ZERO);
        let first = replay.line.clone();
        let rest = first
            .strip_prefix("0\t0\tT\t1 D 100 100 200 200 U\t2 D 600 100 700 200 U\tR\tCovered\t")
            .unwrap();
        let regions: Vec<&str> = rest.split('\t').collect();
        assert_eq!(regions.len(), 2, "{first}");
        assert!(
            regions[0].starts_with("1 D ") && regions[1].starts_with("2 D "),
            "{first}"
        );
        replay.frame(
            1,
            &line("1\tf\t1\t0.9 102 100 202 200"),
            Duration::from_millis(100),
        );
        let second = replay.line.clone();
        let rest = second
            .strip_prefix(
                "1\t100000\tT\t1 D 102 100 202 200 U\t2 P100000 600 100 700 200 U\tR\tHolding\t",
            )
            .unwrap();
        let regions: Vec<&str> = rest.split('\t').collect();
        assert_eq!(regions.len(), 2, "{second}");
        assert!(
            regions[0].starts_with("1 D ") && regions[1].starts_with("2 L "),
            "{second}"
        );
        // Every field after the output is `<id> <D|L> <l t r b>`.
        for region in regions {
            assert_eq!(region.split(' ').count(), 6, "{region}");
        }
        // Track 1's run reaches 3 detections over 0.3 s at 300 ms and is
        // confirmed there; track 2, lost since 0 ms, stays unconfirmed.
        let one = line("2\tf\t1\t0.9 102 100 202 200");
        replay.frame(2, &one, Duration::from_millis(200));
        assert!(
            replay.line.starts_with(
                "2\t200000\tT\t1 D 102 100 202 200 U\t2 P200000 600 100 700 200 U\tR\t"
            ),
            "{}",
            replay.line
        );
        replay.frame(3, &one, Duration::from_millis(300));
        assert!(
            replay.line.starts_with(
                "2\t300000\tT\t1 D 102 100 202 200 C\t2 P300000 600 100 700 200 U\tR\t"
            ),
            "{}",
            replay.line
        );
    }

    #[test]
    fn the_nth_line_gets_the_nth_time() {
        assert_eq!(
            times_at_fps(10.0, 3),
            Ok(vec![
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(200)
            ])
        );
        assert!(times_at_fps(1e12, 3).is_err());
        assert_eq!(
            parse_times("0\r\n0.5\n", 2),
            Ok(vec![Duration::ZERO, Duration::from_millis(500)])
        );
        assert!(parse_times("0\n0.5\n0.5\n", 3).is_err());
        assert!(parse_times("0\n0.5\n", 3).is_err());
        assert!(parse_times("-1\n", 1).is_err());
    }

    #[test]
    fn exactly_one_clock_is_required() {
        let base = "--size 1280x720";
        assert_eq!(
            parse_args(&args(&format!("{base} --fps 30 d.tsv"))),
            Ok(Options {
                size: FrameSize::new(1280, 720).unwrap(),
                clock: Clock::Fps(30.0),
                dump: "d.tsv".to_owned(),
            })
        );
        assert_eq!(
            parse_args(&args(&format!("{base} --times t d.tsv"))).map(|o| o.clock),
            Ok(Clock::Times("t".to_owned()))
        );
        for rest in [
            "d.tsv",
            "--fps 30 --times t d.tsv",
            "--fps 0 d.tsv",
            "--fps NaN d.tsv",
            "--fps 30",
            "--fps 30 a b",
        ] {
            assert!(
                parse_args(&args(&format!("{base} {rest}"))).is_err(),
                "{rest}"
            );
        }
    }
}
