// SPDX-License-Identifier: GPL-3.0-or-later
//! The command line, checked, and the frame list and times it names.
//! Modelled on `garim-vision`'s `gate_dump`, so frames exported for it can
//! be replayed here.

use std::time::Duration;

use garim_app::settings::FaceLost;
use garim_core::FrameSize;

use crate::Failure;
use crate::delay::{Delay, Delays, MOST_JITTER};

/// The pipeline's frame size, as `WIDTH` and `HEIGHT` in
/// `crates/garim-app/src/source.rs` fix it. The capture crops and never
/// scales, so a frame of any other size would make every frame a capture
/// error and the whole run neutral.
pub(crate) const WIDTH: u32 = 1280;
/// See [`WIDTH`].
pub(crate) const HEIGHT: u32 = 720;

/// The tag holds a clip frame's index in 16 bits.
const MOST_FRAMES: usize = u16::MAX as usize;

/// How frame times are given.
#[derive(Debug, PartialEq)]
pub(crate) enum Clock {
    Fps(f64),
    Times(String),
}

/// One run's arguments, checked.
#[derive(Debug, PartialEq)]
pub(crate) struct Options {
    pub(crate) library: String,
    pub(crate) model: String,
    pub(crate) landmarks: String,
    pub(crate) size: FrameSize,
    pub(crate) clock: Clock,
    /// Frame paths given on the command line, or empty with `list`.
    pub(crate) paths: Vec<String>,
    pub(crate) list: Option<String>,
    /// The clip frame delivered first.
    pub(crate) start_at: usize,
    pub(crate) face_lost: FaceLost,
    /// `--frames`: print the frame section after the rows.
    pub(crate) frames: bool,
    /// The delays slept in the wrappers; all zero unless asked.
    pub(crate) delays: Delays,
}

/// The words of the delay flags, before they are checked.
#[derive(Default)]
struct DelayWords {
    detect: Option<String>,
    detect_jitter: Option<String>,
    landmarks: Option<String>,
    landmarks_jitter: Option<String>,
    cover: Option<String>,
    cover_jitter: Option<String>,
    seed: Option<String>,
}

impl DelayWords {
    /// The slot of `flag`, if it is a delay flag.
    fn slot(&mut self, flag: &str) -> Option<&mut Option<String>> {
        Some(match flag {
            "--detect-delay" => &mut self.detect,
            "--detect-jitter" => &mut self.detect_jitter,
            "--landmark-delay" => &mut self.landmarks,
            "--landmark-jitter" => &mut self.landmarks_jitter,
            "--cover-delay" => &mut self.cover,
            "--cover-jitter" => &mut self.cover_jitter,
            "--seed" => &mut self.seed,
            _ => return None,
        })
    }

    fn delays(self) -> Result<Delays, String> {
        let seed = self.seed.map_or(Ok(0), |word| {
            word.parse()
                .map_err(|_| format!("--seed must be a whole number, not {word:?}"))
        })?;
        Ok(Delays {
            detect: delay(self.detect, self.detect_jitter, "--detect")?,
            landmarks: delay(self.landmarks, self.landmarks_jitter, "--landmark")?,
            cover: delay(self.cover, self.cover_jitter, "--cover")?,
            seed,
        })
    }
}

/// Whole milliseconds that fit 32 bits.
fn millis(word: Option<String>, flag: &str) -> Result<Duration, String> {
    word.map_or(Ok(Duration::ZERO), |word| {
        word.parse::<u32>()
            .map(|ms| Duration::from_millis(u64::from(ms)))
            .map_err(|_| format!("{flag} must be whole milliseconds, not {word:?}"))
    })
}

/// One stage's delay and jitter; a jitter above [`MOST_JITTER`] is refused,
/// so the bias of its draw stays below 2^-40 (`delay.rs`).
fn delay(base: Option<String>, jitter: Option<String>, stage: &str) -> Result<Delay, String> {
    let jitter_flag = format!("{stage}-jitter");
    let jitter = millis(jitter, &jitter_flag)?;
    if jitter > MOST_JITTER {
        return Err(format!("{jitter_flag} must be at most 10000 ms"));
    }
    Ok(Delay {
        base: millis(base, &format!("{stage}-delay"))?,
        jitter,
    })
}

/// Stores `value` in `slot`, refusing a flag given twice.
fn once(slot: &mut Option<String>, value: &str, flag: &str) -> Result<(), String> {
    if slot.replace(value.to_owned()).is_some() {
        return Err(format!("{flag} is given twice"));
    }
    Ok(())
}

/// The arguments after the program name, checked; no file is read.
pub(crate) fn parse_args(args: &[String]) -> Result<Options, String> {
    let [
        mut library,
        mut model,
        mut landmarks,
        mut size,
        mut fps,
        mut times,
        mut list,
    ] = [const { None }; 7];
    let [mut start_at, mut face_lost] = [const { None }; 2];
    let mut paths = Vec::new();
    let mut frame_section = false;
    let mut delay_words = DelayWords::default();
    let mut words = args.iter();
    while let Some(word) = words.next() {
        let slot = match word.as_str() {
            // The one flag without a value: the word after it is read anew.
            "--frames" => {
                if std::mem::replace(&mut frame_section, true) {
                    return Err("--frames is given twice".to_owned());
                }
                continue;
            }
            "--onnxruntime" => &mut library,
            "--model" => &mut model,
            "--landmarks" => &mut landmarks,
            "--size" => &mut size,
            "--fps" => &mut fps,
            "--times" => &mut times,
            "--list" => &mut list,
            "--start-at" => &mut start_at,
            "--face-lost" => &mut face_lost,
            word => match delay_words.slot(word) {
                Some(slot) => slot,
                None if word.starts_with("--") => {
                    return Err(format!("unknown option {word:?}"));
                }
                None => {
                    check_frame_path(word)?;
                    paths.push(word.to_owned());
                    continue;
                }
            },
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
        start_at: start_at.map_or(Ok(0), |word| parse_start_at(&word))?,
        face_lost: face_lost.map_or(Ok(FaceLost::Blur), |word| parse_face_lost(&word))?,
        frames: frame_section,
        delays: delay_words.delays()?,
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

/// `1280x720`, the pipeline's size, and nothing else.
fn parse_size(word: &str) -> Result<FrameSize, String> {
    let refused = || format!("--size must be the pipeline's size, {WIDTH}x{HEIGHT}, not {word:?}");
    if word != format!("{WIDTH}x{HEIGHT}") {
        return Err(refused());
    }
    FrameSize::new(WIDTH, HEIGHT).map_err(|_| refused())
}

fn parse_start_at(word: &str) -> Result<usize, String> {
    word.parse()
        .map_err(|_| format!("--start-at must be a frame index, not {word:?}"))
}

fn parse_face_lost(word: &str) -> Result<FaceLost, String> {
    match word {
        "blur" => Ok(FaceLost::Blur),
        "freeze" => Ok(FaceLost::Freeze),
        "cover" => Ok(FaceLost::Cover),
        "show" => Ok(FaceLost::AsIs),
        _ => Err(format!(
            "--face-lost must be blur, freeze, cover or show, not {word:?}"
        )),
    }
}

/// A clip the tag can number, with `start_at` inside it.
pub(crate) fn check_clip(frames: usize, start_at: usize) -> Result<(), String> {
    if frames > MOST_FRAMES {
        return Err(format!(
            "{frames} frames; the tag numbers at most {MOST_FRAMES}"
        ));
    }
    if start_at >= frames {
        return Err(format!(
            "--start-at {start_at} is beyond the clip's {frames} frames"
        ));
    }
    Ok(())
}

/// A frame file holds exactly one 1280x720 BGRA frame.
pub(crate) fn check_frame_length(length: u64) -> Result<(), String> {
    let frame = u64::from(WIDTH) * u64::from(HEIGHT) * 4;
    if length != frame {
        return Err(format!(
            "a frame file holds {length} bytes, not {frame} ({WIDTH}x{HEIGHT} BGRA)"
        ));
    }
    Ok(())
}

/// The frame paths and each frame's time, strictly increasing; every frame
/// file has a frame's length and the clip passes [`check_clip`].
pub(crate) fn paths_and_times(options: &Options) -> Result<(Vec<String>, Vec<Duration>), Failure> {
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
    let times = match &options.clock {
        Clock::Fps(fps) => (0..paths.len()).map(|n| n as f64 / fps).collect(),
        Clock::Times(file) => seconds(&read(file, "--times")?, file)?,
    };
    let times = durations(&times, paths.len())?;
    check_clip(paths.len(), options.start_at).map_err(Failure::Usage)?;
    paths.iter().try_for_each(|path| frame_file(path))?;
    Ok((paths, times))
}

/// One time in seconds per line.
fn seconds(text: &str, file: &str) -> Result<Vec<f64>, Failure> {
    text.lines()
        .map(|line| line.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|_| Failure::Usage(format!("--times {file} holds a line that is not a number")))
}

/// The times as durations: one per frame, strictly increasing.
fn durations(seconds: &[f64], frames: usize) -> Result<Vec<Duration>, Failure> {
    let times: Vec<Duration> = seconds
        .iter()
        .map(|s| Duration::try_from_secs_f64(*s))
        .collect::<Result<_, _>>()
        .map_err(|_| Failure::Usage("a frame time is negative or too large".to_owned()))?;
    if frames == 0 || times.len() != frames {
        return Err(Failure::Usage(format!(
            "{frames} frames and {} times",
            times.len()
        )));
    }
    if times.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Failure::Usage(
            "the frame times are not strictly increasing".to_owned(),
        ));
    }
    Ok(times)
}

/// A frame file exists and has a frame's length.
fn frame_file(path: &str) -> Result<(), Failure> {
    let length = std::fs::metadata(path)
        .map_err(|error| Failure::Setup(format!("cannot read {path}: {error}")))?
        .len();
    check_frame_length(length).map_err(|reason| Failure::Setup(format!("{path}: {reason}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    const MODELS: &str = "--onnxruntime /ort --model y.onnx --landmarks l.onnx";

    #[test]
    fn the_arguments_parse_with_their_defaults() {
        let options = parse_args(&args(&format!("{MODELS} --size 1280x720 --fps 30 a b"))).unwrap();
        assert_eq!(options.clock, Clock::Fps(30.0));
        assert_eq!(options.paths, ["a", "b"]);
        assert_eq!((options.start_at, options.face_lost), (0, FaceLost::Blur));
        let options = parse_args(&args(&format!(
            "{MODELS} --size 1280x720 --times t --list l --start-at 7 --face-lost freeze"
        )))
        .unwrap();
        assert_eq!((options.start_at, options.face_lost), (7, FaceLost::Freeze));
        for refused in ["--face-lost mosaic", "--start-at -1", "--pixels yes"] {
            let line = format!("{MODELS} --size 1280x720 --fps 30 {refused} a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn the_frames_flag_takes_no_value_and_is_refused_twice() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        assert!(!parse_args(&args(&format!("{base} a"))).unwrap().frames);
        // The word after --frames is a frame path, not its value.
        let options = parse_args(&args(&format!("{base} --frames a"))).unwrap();
        assert!(options.frames);
        assert_eq!(options.paths, ["a"]);
        let options = parse_args(&args(&format!("{base} a --frames"))).unwrap();
        assert!(options.frames);
        let twice = parse_args(&args(&format!("{base} --frames --frames a")));
        assert_eq!(twice, Err("--frames is given twice".to_owned()));
    }

    #[test]
    fn the_delay_flags_parse_in_milliseconds() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        let line = format!(
            "{base} --detect-delay 50 --detect-jitter 40 --landmark-delay 30 \
             --landmark-jitter 0 --cover-delay 400 --cover-jitter 10000 --seed 7 a"
        );
        let delays = parse_args(&args(&line)).unwrap().delays;
        let ms = Duration::from_millis;
        let delay = |base, jitter| Delay {
            base: ms(base),
            jitter: ms(jitter),
        };
        assert_eq!(
            delays,
            Delays {
                detect: delay(50, 40),
                landmarks: delay(30, 0),
                cover: delay(400, 10_000),
                seed: 7,
            }
        );
        // A jitter without a delay is a delay of 0 plus the jitter.
        let delays = parse_args(&args(&format!("{base} --landmark-jitter 5 a")))
            .unwrap()
            .delays;
        assert_eq!(delays.landmarks, delay(0, 5));
        for refused in [
            "--detect-delay -1",
            "--detect-delay 1.5",
            "--cover-delay 4294967296",
            "--seed x",
            "--detect-delay 1 --detect-delay 2",
            "--seed 1 --seed 1",
        ] {
            let line = format!("{base} {refused} a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn a_jitter_above_ten_seconds_is_refused() {
        let base = format!("{MODELS} --size 1280x720 --fps 30");
        for flag in ["--detect-jitter", "--landmark-jitter", "--cover-jitter"] {
            assert!(parse_args(&args(&format!("{base} {flag} 10000 a"))).is_ok());
            let line = format!("{base} {flag} 10001 a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn the_seed_defaults_to_zero() {
        let options = parse_args(&args(&format!("{MODELS} --size 1280x720 --fps 30 a"))).unwrap();
        assert_eq!(options.delays, Delays::default());
        assert_eq!(options.delays.seed, 0);
        let line = format!("{MODELS} --size 1280x720 --fps 30 --seed 18446744073709551615 a");
        assert_eq!(parse_args(&args(&line)).unwrap().delays.seed, u64::MAX);
    }

    #[test]
    fn the_size_other_than_1280x720_is_refused() {
        for size in ["1920x1080", "640x480", "1280x721", "1280", "x"] {
            let line = format!("{MODELS} --size {size} --fps 30 a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
        let missing = format!("{MODELS} --fps 30 a");
        assert!(parse_args(&args(&missing)).is_err());
    }

    #[test]
    fn both_or_neither_of_fps_and_times_is_refused() {
        for clock in ["", "--fps 30 --times t", "--fps 0", "--fps nan"] {
            let line = format!("{MODELS} --size 1280x720 {clock} a");
            assert!(parse_args(&args(&line)).is_err(), "{line}");
        }
    }

    #[test]
    fn start_at_beyond_the_clip_is_refused() {
        assert!(check_clip(10, 9).is_ok());
        assert!(check_clip(10, 10).is_err());
        assert!(check_clip(10, 11).is_err());
    }

    #[test]
    fn more_than_65535_frames_are_refused() {
        assert!(check_clip(65_535, 0).is_ok());
        assert!(check_clip(65_536, 0).is_err());
    }

    #[test]
    fn a_frame_file_length_other_than_1280x720x4_is_refused() {
        assert!(check_frame_length(1280 * 720 * 4).is_ok());
        for length in [0, 1280 * 720 * 4 - 1, 1280 * 720 * 4 + 1, 1920 * 1080 * 4] {
            assert!(check_frame_length(length).is_err(), "{length}");
        }
    }
}
