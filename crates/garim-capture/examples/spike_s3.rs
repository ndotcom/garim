// SPDX-License-Identifier: GPL-3.0-or-later
//! Measurement tool for spike S3 (ADR-0008): opens one camera through nokhwa
//! and prints, one `key=value` line per fact, the format it was granted, how
//! long each call took and how evenly 300 frames arrived. Removed when the
//! capture trait's first backend lands (track A6).
//!
//! ```text
//! spike_s3 list
//! spike_s3 open [--exclude <unique id>] <unique id> <case>
//! spike_s3 open --index <n> <case>
//!   case: closest <width>x<height> <frame format> | highest-rate | none
//! ```
//!
//! A device is chosen by unique identifier (macOS), or by `--index <n>`,
//! which is `/dev/video<n>` and is refused unless nokhwa's native backend is
//! Video4Linux: there nokhwa's identifiers are empty (nokhwa-bindings-linux
//! 0.1.4 `src/lib.rs` L106-112), so `--exclude` cannot apply, and
//! `scripts/run_spike_s3_linux.sh` refuses to run while `v4l2loopback`, which
//! Garim Camera would use, is loaded. `list` prints each device's own
//! `index=`, then `unique_id=`, `description=` (on Video4Linux it names the
//! device path) and the name last.
//!
//! On Video4Linux every frame's length is the size of the mapped buffer, not
//! the bytes the driver filled (v4l 0.14.0 `src/io/mmap/stream.rs` L190-209),
//! so `first_len=`, `len_min=` and `len_max=` say nothing about a frame there.
//!
//! Privacy: a frame is never decoded, shown, stored, logged or `Debug`-printed.
//! Per frame only its length and arrival time are kept; the buffer is dropped
//! at once. `scripts/run_spike_s3.sh` (macOS) and
//! `scripts/run_spike_s3_linux.sh` run this under their guards.
//!
//! Exit status: 0 done; 1 output failed; 2 usage; 3 no camera permission;
//! 5 nokhwa returned an error (`error_step=` names the step); 6 excluded or
//! unknown device. 101 is a panic: when a step fails after the stream
//! opened, the camera is dropped and nokhwa's `Drop` unwraps a second
//! `stop_stream`, so a failing stop panics without an `error_step=` line.
//! 134 is an abort (nokhwa issue 247). After 101 or 134 the last
//! `start=`/`done=` pair names the step.

use std::io::{self, Write};
use std::process::ExitCode;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nokhwa::utils::{
    ApiBackend, CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
    Resolution, frame_formats,
};
use nokhwa::{Camera, NokhwaError};

/// Frames read after the first one; spike S1 part 2 used the same sample.
const FRAMES: usize = 300;
/// How long to wait for the answer to the camera prompt.
const PERMISSION_WAIT: Duration = Duration::from_secs(30);

const USAGE: &str = "usage: spike_s3 list
       spike_s3 open [--exclude <unique id>] <unique id> <case>
       spike_s3 open --index <n> <case>
  case: closest <width>x<height> <MJPEG|YUYV|NV12|GRAY|RAWRGB|RAWBGR> | highest-rate | none";

/// What one run of the tool does.
#[derive(Debug, PartialEq)]
enum Command {
    List,
    Open {
        device: Device,
        exclude: Option<String>,
        case: Case,
    },
}

/// How the camera is chosen.
#[derive(Debug, PartialEq)]
enum Device {
    /// nokhwa's unique identifier (`CameraInfo::misc`), checked against a query.
    UniqueId(String),
    /// `CameraIndex::Index`: on Video4Linux the `<n>` of `/dev/video<n>`.
    Index(u32),
}

/// The format request of an `open` run, in nokhwa's `RequestedFormatType` terms.
#[derive(Debug, PartialEq)]
enum Case {
    /// `Closest` to this size at 30 fps in this frame format.
    Closest {
        size: Resolution,
        format: FrameFormat,
    },
    /// `AbsoluteHighestFrameRate`.
    HighestRate,
    /// `None`: nokhwa takes the first format in device order.
    None,
}

impl Case {
    fn label(&self) -> &'static str {
        match self {
            Case::Closest { .. } => "closest",
            Case::HighestRate => "highest-rate",
            Case::None => "none",
        }
    }

    fn request_type(&self) -> RequestedFormatType {
        match self {
            Case::Closest { size, format } => {
                RequestedFormatType::Closest(CameraFormat::new(*size, *format, 30))
            }
            Case::HighestRate => RequestedFormatType::AbsoluteHighestFrameRate,
            Case::None => RequestedFormatType::None,
        }
    }
}

/// Parses the arguments after the program name; the error is the reason,
/// printed before the usage text. Frame format names are nokhwa's own
/// (`FrameFormat::from_str`, upper case).
fn parse_args(args: &[String]) -> Result<Command, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => Ok(Command::List),
        ["open", "--index", index, rest @ ..] => Ok(Command::Open {
            device: Device::Index(parse_index(index)?),
            exclude: None,
            case: parse_case(rest)?,
        }),
        ["open", "--exclude", exclude, rest @ ..] => parse_open(rest, Some((*exclude).to_owned())),
        ["open", rest @ ..] => parse_open(rest, None),
        _ => Err("unknown or missing command".to_owned()),
    }
}

fn parse_open(words: &[&str], exclude: Option<String>) -> Result<Command, String> {
    let [unique_id, rest @ ..] = words else {
        return Err("open needs a unique id and one case".to_owned());
    };
    // Also rejects `--index` after `--exclude`, which could not be honoured.
    if unique_id.starts_with("--") {
        return Err(format!("unexpected option {unique_id:?}"));
    }
    Ok(Command::Open {
        device: Device::UniqueId((*unique_id).to_owned()),
        exclude,
        case: parse_case(rest)?,
    })
}

fn parse_index(word: &str) -> Result<u32, String> {
    parse_digits(word).ok_or_else(|| format!("the index must be a number, not {word:?}"))
}

/// Digits only: `u32::from_str` would also take a leading `+`.
fn parse_digits(word: &str) -> Option<u32> {
    if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    word.parse().ok()
}

fn parse_case(words: &[&str]) -> Result<Case, String> {
    match words {
        ["closest", size, format] => Ok(Case::Closest {
            size: parse_size(size)?,
            format: format
                .parse::<FrameFormat>()
                .map_err(|_| format!("unknown frame format {format:?}"))?,
        }),
        ["highest-rate"] => Ok(Case::HighestRate),
        ["none"] => Ok(Case::None),
        _ => Err("open needs one case".to_owned()),
    }
}

/// `<width>x<height>`, both positive.
fn parse_size(word: &str) -> Result<Resolution, String> {
    let invalid = || format!("the size must be <width>x<height>, not {word:?}");
    let (width, height) = word.split_once('x').ok_or_else(invalid)?;
    match (parse_digits(width), parse_digits(height)) {
        (Some(width), Some(height)) if width > 0 && height > 0 => {
            Ok(Resolution::new(width, height))
        }
        _ => Err(invalid()),
    }
}

/// `--index` bypasses the identifier check and the exclusion of Garim Camera,
/// so it is honoured only where identifiers are empty.
fn index_allowed_on(backend: ApiBackend) -> Result<(), Failure> {
    if backend == ApiBackend::Video4Linux {
        Ok(())
    } else {
        Err(Failure::Usage(format!(
            "--index is for Video4Linux only; this system's backend is {backend}"
        )))
    }
}

/// Median and worst interval between consecutive arrivals (offsets from one
/// start), or `None` for fewer than two arrivals. An even count of
/// intervals gives the mean of the two middle ones.
fn summarise(arrivals: &[Duration]) -> Option<(Duration, Duration)> {
    let mut intervals: Vec<Duration> = arrivals
        .windows(2)
        .map(|pair| pair[1].saturating_sub(pair[0]))
        .collect();
    intervals.sort_unstable();
    let worst = *intervals.last()?;
    let middle = intervals.len() / 2;
    let median = if intervals.len() % 2 == 1 {
        intervals[middle]
    } else {
        (intervals[middle - 1] + intervals[middle]) / 2
    };
    Some((median, worst))
}

/// Why a run stopped; each maps to the exit status the runner reads.
enum Failure {
    Output(io::Error),
    Usage(String),
    Permission(&'static str),
    Nokhwa {
        step: &'static str,
        error: NokhwaError,
    },
    Device(String),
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
            Failure::Usage(_) => 2,
            Failure::Permission(_) => 3,
            Failure::Nokhwa { .. } => 5,
            Failure::Device(_) => 6,
        }
    }

    fn report(&self, err: &mut impl Write) -> io::Result<()> {
        match self {
            Failure::Output(error) => writeln!(err, "spike_s3: cannot write output: {error}"),
            Failure::Usage(reason) => writeln!(err, "spike_s3: {reason}\n{USAGE}"),
            Failure::Permission(reason) => writeln!(err, "spike_s3: {reason}"),
            Failure::Nokhwa { step, error } => writeln!(err, "error_step={step}\nerror={error}"),
            Failure::Device(reason) => writeln!(err, "spike_s3: {reason}"),
        }
    }
}

fn wall_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// Runs one blocking nokhwa call between a `start=` and a `done=` line, both
/// flushed, so that the runner can name a call that never returns.
fn step<T>(
    out: &mut impl Write,
    name: &'static str,
    call: impl FnOnce() -> Result<T, NokhwaError>,
) -> Result<T, Failure> {
    writeln!(out, "start={name} wall_ms={}", wall_ms())?;
    out.flush()?;
    let began = Instant::now();
    let result = call();
    let micros = began.elapsed().as_micros();
    writeln!(out, "done={name} micros={micros} wall_ms={}", wall_ms())?;
    out.flush()?;
    result.map_err(|error| Failure::Nokhwa { step: name, error })
}

fn backend() -> Result<ApiBackend, Failure> {
    nokhwa::native_api_backend()
        .ok_or_else(|| Failure::Device("no native capture backend on this system".to_owned()))
}

/// Lists devices only: creating a `Camera` to read its formats would already
/// configure the device (nokhwa-bindings-macos `set_all`), which is where
/// issue 247 aborts. Formats come from `scripts/camera_in_use.swift --formats`.
fn list(out: &mut impl Write) -> Result<(), Failure> {
    // Read, not requested: listing must never raise the camera prompt.
    writeln!(out, "authorized={}", u8::from(nokhwa::nokhwa_check()))?;
    let backend = backend()?;
    let devices = step(out, "query", || nokhwa::query(backend))?;
    for device in &devices {
        // The name goes last: it may hold spaces, tabs or `=`. Tabs and line
        // breaks in the description would shift the name's field.
        writeln!(
            out,
            "index={}\tunique_id={}\tdescription={}\tname={}",
            device.index(),
            device.misc(),
            device.description().replace(['\t', '\n'], " "),
            device.human_name()
        )?;
    }
    Ok(())
}

/// Asks for camera access and waits for the answer. A prompt, if one shows,
/// is charged to the application hosting the shell and answered by a person.
fn wait_for_permission() -> Result<(), Failure> {
    let (sender, receiver) = mpsc::channel();
    nokhwa::nokhwa_initialize(move |granted| {
        // After a timeout the receiver is gone and nobody is left to tell.
        let _ = sender.send(granted);
    });
    match receiver.recv_timeout(PERMISSION_WAIT) {
        Ok(true) => Ok(()),
        Ok(false) => Err(Failure::Permission("camera access was refused")),
        Err(_) => Err(Failure::Permission("no answer to the camera prompt")),
    }
}

/// A unique identifier must name a queried device and not the excluded one;
/// an index (Video4Linux only, `index_allowed_on`) is passed on unchecked.
fn camera_index(
    out: &mut impl Write,
    device: &Device,
    exclude: Option<&str>,
    backend: ApiBackend,
) -> Result<CameraIndex, Failure> {
    let unique_id = match device {
        Device::Index(index) => return Ok(CameraIndex::Index(*index)),
        Device::UniqueId(unique_id) => unique_id,
    };
    if exclude == Some(unique_id.as_str()) {
        return Err(Failure::Device(format!("{unique_id} is excluded")));
    }
    let devices = step(out, "query", || nokhwa::query(backend))?;
    if devices.iter().any(|device| device.misc() == *unique_id) {
        Ok(CameraIndex::String(unique_id.clone()))
    } else {
        Err(Failure::Device(format!(
            "no device with unique id {unique_id}"
        )))
    }
}

fn print_format(out: &mut impl Write, key: &str, format: CameraFormat) -> io::Result<()> {
    writeln!(
        out,
        "{key} width={} height={} format={} fps={}",
        format.width(),
        format.height(),
        format.format(),
        format.frame_rate()
    )
}

/// Length of the next frame; the buffer is dropped before this returns.
/// `frame_raw`, not `frame`: `frame` re-reads the active format and drains
/// the queue on every call.
fn next_frame_len(camera: &mut Camera) -> Result<usize, NokhwaError> {
    camera.frame_raw().map(|frame| frame.len())
}

/// Reads `FRAMES` frames, keeping only each one's length and arrival offset.
fn read_frames(camera: &mut Camera) -> Result<(Vec<usize>, Vec<Duration>), NokhwaError> {
    let mut lengths = Vec::with_capacity(FRAMES);
    let mut arrivals = Vec::with_capacity(FRAMES);
    let start = Instant::now();
    for _ in 0..FRAMES {
        lengths.push(next_frame_len(camera)?);
        arrivals.push(start.elapsed());
    }
    Ok((lengths, arrivals))
}

fn print_frames(out: &mut impl Write, lengths: &[usize], arrivals: &[Duration]) -> io::Result<()> {
    writeln!(out, "frames={}", lengths.len())?;
    if let Some((median, worst)) = summarise(arrivals) {
        writeln!(out, "interval_median_us={}", median.as_micros())?;
        writeln!(out, "interval_worst_us={}", worst.as_micros())?;
    }
    let min = lengths.iter().min().copied().unwrap_or(0);
    let max = lengths.iter().max().copied().unwrap_or(0);
    writeln!(out, "len_min={min}\nlen_max={max}")
}

fn open(
    out: &mut impl Write,
    device: &Device,
    exclude: Option<&str>,
    case: &Case,
) -> Result<(), Failure> {
    let backend = backend()?;
    // Before the permission request, so that a refused run raises no prompt.
    if let Device::Index(_) = device {
        index_allowed_on(backend)?;
    }
    writeln!(out, "case={}", case.label())?;
    wait_for_permission()?;
    let index = camera_index(out, device, exclude, backend)?;
    // Every frame format, so that no decoder filters out what the device offers.
    let request = RequestedFormat::with_formats(case.request_type(), frame_formats());
    let mut camera = step(out, "create", || {
        Camera::with_backend(index, request, backend)
    })?;
    print_format(out, "nokhwa_format", camera.camera_format())?;
    step(out, "open_stream", || camera.open_stream())?;
    let active = step(out, "refresh_format", || camera.refresh_camera_format())?;
    print_format(out, "active_format", active)?;
    let first = step(out, "first_frame", || next_frame_len(&mut camera))?;
    writeln!(out, "first_len={first}")?;
    let (lengths, arrivals) = step(out, "frames", || read_frames(&mut camera))?;
    step(out, "stop_stream", || camera.stop_stream())?;
    print_frames(out, &lengths, &arrivals)?;
    // nokhwa's `Drop` stops the stream again (and unwraps that result) and
    // unlocks the device, so it is timed as a step of its own.
    step(out, "drop", || {
        drop(camera);
        Ok(())
    })
}

fn run(out: &mut impl Write) -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args).map_err(Failure::Usage)? {
        Command::List => list(out),
        Command::Open {
            device,
            exclude,
            case,
        } => open(out, &device, exclude.as_deref(), &case),
    }
}

fn main() -> ExitCode {
    let mut out = io::stdout().lock();
    match run(&mut out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            // Nothing is left to report a failure to write these.
            let _ = out.flush();
            let _ = failure.report(&mut io::stderr().lock());
            ExitCode::from(failure.exit_status())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(line: &str) -> Vec<String> {
        line.split_whitespace().map(String::from).collect()
    }

    fn millis(offsets: &[u64]) -> Vec<Duration> {
        offsets.iter().copied().map(Duration::from_millis).collect()
    }

    #[test]
    fn summary_needs_two_arrivals() {
        assert_eq!(summarise(&[]), None);
        assert_eq!(summarise(&millis(&[5])), None);
    }

    #[test]
    fn summary_of_odd_interval_count_takes_the_middle() {
        // Intervals 10, 30, 20 ms.
        let got = summarise(&millis(&[0, 10, 40, 60]));
        assert_eq!(
            got,
            Some((Duration::from_millis(20), Duration::from_millis(30)))
        );
    }

    #[test]
    fn summary_of_even_interval_count_averages_the_two_middles() {
        // Intervals 10, 40, 20, 30 ms: middles 20 and 30.
        let got = summarise(&millis(&[0, 10, 50, 70, 100]));
        assert_eq!(
            got,
            Some((Duration::from_millis(25), Duration::from_millis(40)))
        );
    }

    #[test]
    fn summary_reports_an_outlier_as_worst_without_moving_the_median() {
        let got = summarise(&millis(&[0, 33, 66, 99, 599, 632]));
        assert_eq!(
            got,
            Some((Duration::from_millis(33), Duration::from_millis(500)))
        );
    }

    #[test]
    fn parses_list() {
        assert_eq!(parse_args(&args("list")), Ok(Command::List));
    }

    fn closest(width: u32, height: u32, format: FrameFormat) -> Case {
        Case::Closest {
            size: Resolution::new(width, height),
            format,
        }
    }

    #[test]
    fn parses_each_open_case() {
        let open = |case| Command::Open {
            device: Device::UniqueId("ID".into()),
            exclude: None,
            case,
        };
        assert_eq!(
            parse_args(&args("open ID highest-rate")),
            Ok(open(Case::HighestRate))
        );
        assert_eq!(parse_args(&args("open ID none")), Ok(open(Case::None)));
        assert_eq!(
            parse_args(&args("open ID closest 640x480 YUYV")),
            Ok(open(closest(640, 480, FrameFormat::YUYV)))
        );
        assert_eq!(
            parse_args(&args("open ID closest 1280x720 MJPEG")),
            Ok(open(closest(1280, 720, FrameFormat::MJPEG)))
        );
    }

    #[test]
    fn parses_exclusion_before_the_device() {
        assert_eq!(
            parse_args(&args("open --exclude GARIM ID none")),
            Ok(Command::Open {
                device: Device::UniqueId("ID".into()),
                exclude: Some("GARIM".into()),
                case: Case::None,
            })
        );
    }

    #[test]
    fn parses_selection_by_index() {
        assert_eq!(
            parse_args(&args("open --index 0 none")),
            Ok(Command::Open {
                device: Device::Index(0),
                exclude: None,
                case: Case::None,
            })
        );
        assert_eq!(
            parse_args(&args("open --index 2 closest 1280x720 MJPEG")),
            Ok(Command::Open {
                device: Device::Index(2),
                exclude: None,
                case: closest(1280, 720, FrameFormat::MJPEG),
            })
        );
    }

    #[test]
    fn missing_or_extra_arguments_are_usage_errors() {
        for line in [
            "",
            "list extra",
            "open",
            "open ID",
            "open ID closest",
            "open ID closest YUYV",
            "open ID closest 1280x720",
            "open ID closest 1280x720 YUYV extra",
            "open ID none extra",
            "open ID highest-rate extra",
            "open --exclude",
            "open --exclude GARIM",
            "open --exclude GARIM ID",
            "open ID fastest",
            "open ID closest 1280x720 yuyv",
            "frobnicate",
        ] {
            assert!(parse_args(&args(line)).is_err(), "accepted {line:?}");
        }
    }

    #[test]
    fn malformed_sizes_are_usage_errors() {
        for size in [
            "1280",
            "1280x",
            "x720",
            "1280x720x3",
            "0x720",
            "1280x0",
            "0x0",
            "-1x720",
            "+1280x720",
            "99999999999x720",
            "axb",
            "1280X720",
            "1280x 720",
        ] {
            let line = ["open", "ID", "closest", size, "MJPEG"].map(String::from);
            assert!(parse_args(&line).is_err(), "accepted size {size:?}");
        }
    }

    #[test]
    fn malformed_index_selections_are_usage_errors() {
        for line in [
            "open --index",
            "open --index none",
            "open --index 0",
            "open --index -1 none",
            "open --index +1 none",
            "open --index 4294967296 none",
            "open --index x none",
            "open --index 0x1 none",
            "open --index 0 ID none",
            "open --index 0 --exclude GARIM none",
            "open --exclude GARIM --index 0 none",
            "open ID --index 0 none",
            "open --index 0 none extra",
        ] {
            assert!(parse_args(&args(line)).is_err(), "accepted {line:?}");
        }
    }

    #[test]
    fn selection_by_index_is_for_video4linux_only() {
        assert!(index_allowed_on(ApiBackend::Video4Linux).is_ok());
        for backend in [ApiBackend::AVFoundation, ApiBackend::MediaFoundation] {
            assert!(index_allowed_on(backend).is_err(), "allowed on {backend}");
        }
    }
}
