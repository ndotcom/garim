// SPDX-License-Identifier: GPL-3.0-or-later
//! Measurement tool for spike S3 on the capture trait (ADR-0013): opens one
//! camera through `SystemCapture` and prints, one `key=value` line per fact,
//! how long each call took, how evenly 300 frames arrived and what the
//! backend saw. On Windows and macOS it goes through the in-process
//! backend, `MediaFoundation` and `AvFoundation`, which is what the capture
//! process itself runs: the spike never starts a capture process (it would
//! start itself as the child). `scripts/run_spike_s3.sh` runs it under its
//! guards.
//!
//! ```text
//! spike_s3 list
//! spike_s3 open [--exclude <id>] <id> <width>x<height> <fps|max>
//! spike_s3 watch <id> <width>x<height> <fps>
//! ```
//!
//! `list` prints each device as `index=`, `unique_id=`, `description=`
//! (empty) and the name last; it reads no frame and asks no permission.
//! `open` opens at that output size and rate (`max`: the highest rate a
//! format of that size lists), reads 300 frames and closes. `watch` keeps
//! the camera open and reads `close`, `open` and `quit` on stdin; on an
//! error it prints the kind, closes, polls the device list every 250 ms,
//! reopens, and prints the time from the device's return to the first
//! frame, and every generation change.
//!
//! `open` and `watch` refuse unless `GARIM_OPEN_REAL_CAMERA` is
//! `the-developer-is-present` (`.claude/rules/engineering.md`, "Checks on a
//! real camera", says who may set it and when). No script sets it. The value
//! is in the repository: the gate stops an accidental run, not a deliberate
//! one. `list` needs no variable: it starts no stream.
//!
//! Privacy: frames are converted by the backend into its pool; this tool
//! keeps only each frame's stamp. Nothing is shown, stored or logged.
//!
//! Exit status: 0 done; 1 output failed; 2 usage, or
//! `open`/`watch` without the variable; 3 no camera permission (refused,
//! or no answer to the prompt within 30 s); 5 a capture error
//! (`error_step=` names the step, `error=` the kind and recovery); 6
//! excluded or unknown device; 7 this system has no capture backend.

use std::ffi::{OsStr, OsString};
use std::io::{self, BufRead, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
use garim_capture::AvFoundation;
#[cfg(windows)]
use garim_capture::MediaFoundation;
#[cfg(not(any(windows, target_os = "macos")))]
use garim_capture::SystemCapture;
use garim_capture::{
    Access, Capture, CaptureRequest, DeviceId, Diagnostics, FrameReceiver, WhenGone,
    camera_diagnostics, serve_main_thread_until,
};
use garim_core::{CaptureErrorKind, CaptureGeneration, FrameSize, Recovery, StageError};

/// Frames read after the first one; spike S1 part 2 used the same sample.
const FRAMES: usize = 300;
/// How long the answer to the camera prompt is waited for.
const PERMISSION_WAIT: Duration = Duration::from_secs(30);
/// Between polls of the device list, and the frame wait between two
/// looks at stdin in `watch`.
const POLL: Duration = Duration::from_millis(250);
/// The longest wait for one frame.
const FRAME_WAIT: Duration = Duration::from_secs(2);

const USAGE: &str = "usage: spike_s3 list
       spike_s3 open [--exclude <id>] <id> <width>x<height> <fps|max>
       spike_s3 watch <id> <width>x<height> <fps>";

const CONSENT_VARIABLE: &str = "GARIM_OPEN_REAL_CAMERA";
const CONSENT_VALUE: &str = "the-developer-is-present";
/// Names the variable but not its value, so that a pasted error line is not
/// a working command.
const REFUSAL: &str = "open and watch need GARIM_OPEN_REAL_CAMERA; see \
.claude/rules/engineering.md, \"Checks on a real camera\", and the top of \
crates/garim-capture/examples/spike_s3.rs";

/// Whether `consent` is exactly the value: no trimming, no case folding.
fn consents(consent: Option<&OsStr>) -> bool {
    consent == Some(OsStr::new(CONSENT_VALUE))
}

/// The rate an `open` asks for.
#[derive(Debug, PartialEq)]
enum Rate {
    Fps(NonZeroU32),
    /// The highest rate a format of the requested size lists.
    Max,
}

/// What one run of the tool does.
#[derive(Debug, PartialEq)]
enum Command {
    List,
    Open {
        exclude: Option<String>,
        id: String,
        size: FrameSize,
        rate: Rate,
    },
    Watch {
        id: String,
        size: FrameSize,
        fps: NonZeroU32,
    },
}

/// Parses the arguments after the program name; the error is the reason,
/// printed before the usage text.
fn parse_args(args: &[String]) -> Result<Command, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] => Ok(Command::List),
        ["open", "--exclude", exclude, rest @ ..] => parse_open(rest, Some((*exclude).to_owned())),
        ["open", rest @ ..] => parse_open(rest, None),
        ["watch", id, size, fps] => Ok(Command::Watch {
            id: parse_id(id)?,
            size: parse_size(size)?,
            fps: parse_fps(fps)?,
        }),
        _ => Err("unknown or missing command".to_owned()),
    }
}

fn parse_open(words: &[&str], exclude: Option<String>) -> Result<Command, String> {
    let [id, size, rate] = words else {
        return Err("open needs an id, a size and a rate".to_owned());
    };
    let rate = match *rate {
        "max" => Rate::Max,
        fps => Rate::Fps(parse_fps(fps)?),
    };
    Ok(Command::Open {
        exclude,
        id: parse_id(id)?,
        size: parse_size(size)?,
        rate,
    })
}

/// Refuses an option where the id belongs.
fn parse_id(word: &str) -> Result<String, String> {
    if word.starts_with("--") {
        return Err(format!("unexpected option {word:?}"));
    }
    Ok(word.to_owned())
}

/// Digits only: `u32::from_str` would also take a leading `+`.
fn parse_digits(word: &str) -> Option<u32> {
    if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    word.parse().ok()
}

fn parse_fps(word: &str) -> Result<NonZeroU32, String> {
    parse_digits(word)
        .and_then(NonZeroU32::new)
        .ok_or_else(|| format!("the rate must be a positive number or max, not {word:?}"))
}

/// `<width>x<height>`, both positive.
fn parse_size(word: &str) -> Result<FrameSize, String> {
    let invalid = || format!("the size must be <width>x<height>, not {word:?}");
    let (width, height) = word.split_once('x').ok_or_else(invalid)?;
    match (parse_digits(width), parse_digits(height)) {
        (Some(width), Some(height)) => FrameSize::new(width, height).map_err(|_| invalid()),
        _ => Err(invalid()),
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
    Permission,
    Capture {
        step: &'static str,
        error: StageError,
    },
    Device(String),
    NoBackend,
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
            Failure::Permission => 3,
            Failure::Capture { .. } => 5,
            Failure::Device(_) => 6,
            Failure::NoBackend => 7,
        }
    }

    fn report(&self, err: &mut impl Write) -> io::Result<()> {
        match self {
            Failure::Output(error) => writeln!(err, "spike_s3: cannot write output: {error}"),
            Failure::Usage(reason) => writeln!(err, "spike_s3: {reason}\n{USAGE}"),
            Failure::Permission => writeln!(err, "spike_s3: no camera permission"),
            Failure::Capture { step, error } => {
                writeln!(err, "error_step={step}\n{}", error_line(*error))
            }
            Failure::Device(reason) => writeln!(err, "spike_s3: {reason}"),
            Failure::NoBackend => writeln!(err, "spike_s3: this system has no capture backend"),
        }
    }
}

/// `error=<kind> recovery=<recovery>`.
fn error_line(error: StageError) -> String {
    match error.stage {
        garim_core::Stage::Capture(kind) => {
            format!("error={kind:?} recovery={:?}", error.recovery)
        }
        stage => format!("error={stage:?} recovery={:?}", error.recovery),
    }
}

fn wall_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// Runs one blocking call between a `start=` and a `done=` line, both
/// flushed, so that the runner can name a call that never returns.
fn step<T>(
    out: &mut impl Write,
    name: &'static str,
    call: impl FnOnce() -> Result<T, StageError>,
) -> Result<T, Failure> {
    writeln!(out, "start={name} wall_ms={}", wall_ms())?;
    out.flush()?;
    let began = Instant::now();
    let result = call();
    let micros = began.elapsed().as_micros();
    writeln!(out, "done={name} micros={micros} wall_ms={}", wall_ms())?;
    out.flush()?;
    result.map_err(|error| Failure::Capture { step: name, error })
}

fn list(out: &mut impl Write, capture: &impl Capture) -> Result<(), Failure> {
    let devices = step(out, "devices", || capture.devices())?;
    for (index, device) in devices.iter().enumerate() {
        // The name goes last: it may hold spaces, tabs or `=`.
        writeln!(
            out,
            "index={index}\tunique_id={}\tdescription=\tname={}",
            device.id.0, device.name
        )?;
    }
    Ok(())
}

/// A listed device that is not excluded.
fn checked_id(
    capture: &impl Capture,
    id: &str,
    exclude: Option<&str>,
) -> Result<DeviceId, Failure> {
    if exclude == Some(id) {
        return Err(Failure::Device(format!("{id} is excluded")));
    }
    let devices = capture.devices().map_err(|error| Failure::Capture {
        step: "devices",
        error,
    })?;
    if devices.iter().any(|device| device.id.0 == id) {
        Ok(DeviceId(id.to_owned()))
    } else {
        Err(Failure::Device(format!("no device with unique id {id}")))
    }
}

/// The highest whole rate a format of `size` lists, for `max`.
fn highest_rate(
    capture: &impl Capture,
    id: &DeviceId,
    size: FrameSize,
) -> Result<NonZeroU32, Failure> {
    let formats = capture.formats(id).map_err(|error| Failure::Capture {
        step: "formats",
        error,
    })?;
    let highest = formats
        .iter()
        .filter(|format| format.size == size)
        .flat_map(|format| format.rates.iter().map(|range| range.max_fps))
        .fold(0.0_f64, f64::max);
    // A device lists 30 as 30.000030518; within the backend's tolerance.
    NonZeroU32::new((highest + 0.001).floor() as u32)
        .ok_or_else(|| Failure::Device(format!("no format of {}x{}", size.width(), size.height())))
}

/// A camera system and how to read its cameras' diagnostics. Everything
/// that holds an open camera is generic over it: where the system has no
/// backend its camera type is uninhabited (`Infallible`), and lints such as
/// `unreachable_code` judge generic code without that instantiation, so the
/// same source compiles warning-free on every system.
struct Tool<S: Capture> {
    capture: S,
    diagnostics: fn(&S::Camera) -> Option<Diagnostics>,
}

type Opened<C> = (C, Vec<FrameReceiver>);

/// Asks for camera access, waits up to 30 s for the answer to the prompt,
/// then opens once; a refusal, no answer in time, or `open`'s own
/// `Permission` is [`Failure::Permission`].
fn open_camera<S: Capture>(
    out: &mut impl Write,
    tool: &Tool<S>,
    id: &DeviceId,
    request: CaptureRequest,
) -> Result<Opened<S::Camera>, Failure> {
    wait_for_access(&tool.capture)?;
    match step(out, "open", || tool.capture.open(id, request)) {
        Err(Failure::Capture { error, .. })
            if error == StageError::capture(CaptureErrorKind::Permission) =>
        {
            Err(Failure::Permission)
        }
        other => other,
    }
}

/// `Ok` once access is granted, waiting at most [`PERMISSION_WAIT`] for
/// the answer when the system is asking the user. The answer comes on a
/// system queue; the main thread keeps serving its run loop meanwhile.
fn wait_for_access(capture: &impl Capture) -> Result<(), Failure> {
    let (sender, answers) = mpsc::channel();
    let access = capture.request_access(Box::new(move |granted| {
        // The receiver is gone only after the wait gave up.
        let _ = sender.send(granted);
    }));
    let granted = match access {
        Access::Granted => true,
        Access::Refused => false,
        Access::Pending => answers.recv_timeout(PERMISSION_WAIT).unwrap_or(false),
    };
    if granted {
        Ok(())
    } else {
        Err(Failure::Permission)
    }
}

fn request(size: FrameSize, fps: NonZeroU32) -> CaptureRequest {
    CaptureRequest {
        output_size: size,
        fps,
        consumers: NonZeroU8::MIN,
        when_gone: WhenGone::OpenDefault,
    }
}

/// Reads `FRAMES` frames, keeping only each one's capture time offset and
/// counting generation changes.
fn read_frames(receiver: &mut FrameReceiver) -> Result<(Vec<Duration>, usize), StageError> {
    let mut arrivals = Vec::with_capacity(FRAMES);
    let mut changes = 0;
    let mut current: Option<(CaptureGeneration, Duration)> = None;
    for _ in 0..FRAMES {
        let stamp = receiver.next_frame(FRAME_WAIT)?.stamp();
        let time = stamp.time().as_duration();
        let start = match current {
            Some((generation, start)) if generation == stamp.generation() => start,
            Some(_) | None => {
                changes += usize::from(current.is_some());
                current = Some((stamp.generation(), time));
                time
            }
        };
        arrivals.push(time.saturating_sub(start));
    }
    Ok((arrivals, changes))
}

fn open<S: Capture>(
    out: &mut impl Write,
    tool: &Tool<S>,
    exclude: Option<&str>,
    id: &str,
    size: FrameSize,
    rate: &Rate,
) -> Result<(), Failure> {
    let id = checked_id(&tool.capture, id, exclude)?;
    let fps = match rate {
        Rate::Fps(fps) => *fps,
        Rate::Max => highest_rate(&tool.capture, &id, size)?,
    };
    writeln!(out, "case={}x{} fps={fps}", size.width(), size.height())?;
    let (camera, mut receivers) = open_camera(out, tool, &id, request(size, fps))?;
    let receiver = &mut receivers[0];
    step(out, "first_frame", || {
        receiver.next_frame(FRAME_WAIT).map(drop)
    })?;
    let (arrivals, changes) = step(out, "frames", || read_frames(receiver))?;
    writeln!(out, "frames={}", arrivals.len())?;
    if let Some((median, worst)) = summarise(&arrivals) {
        writeln!(out, "interval_median_us={}", median.as_micros())?;
        writeln!(out, "interval_worst_us={}", worst.as_micros())?;
    }
    writeln!(out, "generation_changes={changes}")?;
    print_diagnostics(out, &camera, tool.diagnostics)?;
    step(out, "close", move || {
        drop(camera);
        Ok(())
    })
}

/// What the backend saw, when the system's camera can tell.
fn print_diagnostics<C>(
    out: &mut impl Write,
    camera: &C,
    diagnostics: fn(&C) -> Option<Diagnostics>,
) -> io::Result<()> {
    let Some(seen) = diagnostics(camera) else {
        return Ok(());
    };
    let fourcc = |code: [u8; 4]| String::from_utf8_lossy(&code).into_owned();
    let active = seen.active;
    writeln!(
        out,
        "active_format width={} height={} fourcc={} fps_min={} fps_max={}",
        active.size.width(),
        active.size.height(),
        fourcc(active.code),
        active.min_fps,
        active.max_fps
    )?;
    writeln!(out, "requested_fourcc={}", fourcc(seen.requested_code))?;
    writeln!(
        out,
        "buffer_fourcc={}",
        seen.last_buffer_code.map_or("none".into(), fourcc)
    )?;
    writeln!(out, "matrix={:?}", seen.last_matrix)?;
    writeln!(
        out,
        "pool_drops={}\nlate_drops={}",
        seen.pool_drops, seen.late_drops
    )?;
    writeln!(
        out,
        "refused_unknown_code={}\nrefused_out_of_bounds={}",
        seen.unknown_code, seen.out_of_bounds
    )?;
    writeln!(
        out,
        "refused_flagged={}\nrefused_undecoded={}",
        seen.flagged, seen.undecoded
    )
}

/// Lines from stdin, read on a thread of their own.
fn stdin_lines() -> Receiver<String> {
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            if sender.send(line.trim().to_owned()).is_err() {
                break;
            }
        }
    });
    receiver
}

/// Polls the device list every 250 ms until `id` is listed again.
fn wait_for_device(
    out: &mut impl Write,
    capture: &impl Capture,
    id: &DeviceId,
) -> Result<(), Failure> {
    loop {
        if capture
            .devices()
            .is_ok_and(|devices| devices.iter().any(|d| d.id == *id))
        {
            writeln!(out, "device_listed wall_ms={}", wall_ms())?;
            return Ok(());
        }
        std::thread::sleep(POLL);
    }
}

/// What `watch` holds: the open camera, its receiver, the last generation,
/// and when the device came back (until the first frame after it).
struct Watching<S: Capture> {
    opened: Option<Opened<S::Camera>>,
    generation: Option<CaptureGeneration>,
    returned: Option<Instant>,
}

impl<S: Capture> Watching<S> {
    fn reopen(
        &mut self,
        out: &mut impl Write,
        tool: &Tool<S>,
        id: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(), Failure> {
        self.opened = Some(open_camera(out, tool, id, request)?);
        Ok(())
    }

    /// One wait for a frame; on an error, close, wait for the device and
    /// reopen.
    fn tick(
        &mut self,
        out: &mut impl Write,
        tool: &Tool<S>,
        id: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(), Failure> {
        let Some((_, receivers)) = self.opened.as_mut() else {
            std::thread::sleep(POLL);
            return Ok(());
        };
        match receivers[0].next_frame(POLL) {
            Ok(frame) => self.frame_seen(out, tool, frame.stamp().generation()),
            Err(error) if error.stage == garim_core::Stage::Capture(CaptureErrorKind::Timeout) => {
                Ok(())
            }
            Err(error) => {
                writeln!(out, "{} wall_ms={}", error_line(error), wall_ms())?;
                self.opened = None;
                writeln!(out, "closed wall_ms={}", wall_ms())?;
                if error.recovery == Recovery::Fatal {
                    return Err(Failure::NoBackend);
                }
                wait_for_device(out, &tool.capture, id)?;
                self.returned = Some(Instant::now());
                self.reopen(out, tool, id, request)
            }
        }
    }

    fn frame_seen(
        &mut self,
        out: &mut impl Write,
        tool: &Tool<S>,
        generation: CaptureGeneration,
    ) -> Result<(), Failure> {
        if let Some(returned) = self.returned.take() {
            writeln!(
                out,
                "return_to_first_frame_ms={}",
                returned.elapsed().as_millis()
            )?;
        }
        if self.generation != Some(generation) {
            self.generation = Some(generation);
            writeln!(out, "generation_change wall_ms={}", wall_ms())?;
            if let Some((camera, _)) = &self.opened {
                print_diagnostics(out, camera, tool.diagnostics)?;
            }
        }
        Ok(())
    }
}

fn watch<S: Capture>(
    out: &mut impl Write,
    tool: &Tool<S>,
    id: &str,
    size: FrameSize,
    fps: NonZeroU32,
) -> Result<(), Failure> {
    let id = checked_id(&tool.capture, id, None)?;
    let request = request(size, fps);
    let commands = stdin_lines();
    let mut watching = Watching::<S> {
        opened: None,
        generation: None,
        returned: None,
    };
    watching.reopen(out, tool, &id, request)?;
    loop {
        match commands.try_recv().as_deref() {
            Ok("quit") => return Ok(()),
            Ok("close") => {
                step(out, "close", || {
                    watching.opened = None;
                    Ok(())
                })?;
            }
            Ok("open") if watching.opened.is_none() => {
                watching.returned = Some(Instant::now());
                watching.reopen(out, tool, &id, request)?;
            }
            Ok(other) => writeln!(out, "ignored_command={other}")?,
            Err(_) => {}
        }
        watching.tick(out, tool, &id, request)?;
    }
}

/// Parses, refuses `open` and `watch` without the consent value before any
/// call into `tool.capture`, checks that the system has a backend, then
/// runs the command.
fn run<S: Capture>(
    out: &mut impl Write,
    tool: &Tool<S>,
    args: &[String],
    consent: Option<&OsStr>,
) -> Result<(), Failure> {
    let command = parse_args(args).map_err(Failure::Usage)?;
    if matches!(command, Command::Open { .. } | Command::Watch { .. }) && !consents(consent) {
        return Err(Failure::Usage(REFUSAL.to_owned()));
    }
    if let Err(error) = tool.capture.devices()
        && error.recovery == Recovery::Fatal
    {
        return Err(Failure::NoBackend);
    }
    match command {
        Command::List => list(out, &tool.capture),
        Command::Open {
            exclude,
            id,
            size,
            rate,
        } => open(out, tool, exclude.as_deref(), &id, size, &rate),
        Command::Watch { id, size, fps } => watch(out, tool, &id, size, fps),
    }
}

/// Runs the tool on this system's capture and returns its exit status.
/// Every camera has been dropped, so closed, by the time this returns.
fn run_to_status(args: &[String], consent: Option<&OsStr>) -> u8 {
    let tool = Tool {
        #[cfg(not(any(windows, target_os = "macos")))]
        capture: SystemCapture,
        #[cfg(windows)]
        capture: MediaFoundation,
        #[cfg(target_os = "macos")]
        capture: AvFoundation,
        diagnostics: camera_diagnostics,
    };
    let mut out = io::stdout().lock();
    let status = match run(&mut out, &tool, args, consent) {
        Ok(()) => 0,
        Err(failure) => {
            // Nothing is left to report a failure to write these.
            let _ = out.flush();
            let _ = failure.report(&mut io::stderr().lock());
            failure.exit_status()
        }
    };
    let _ = out.flush();
    status
}

/// The tool runs on another thread; the main thread serves what the
/// system's capture needs of it until the tool is done. The arguments and
/// the consent variable are read here, before that thread exists.
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let consent: Option<OsString> = std::env::var_os(CONSENT_VARIABLE);
    let tool = std::thread::spawn(move || run_to_status(&args, consent.as_deref()));
    serve_main_thread_until(|| tool.is_finished());
    // A panic in the tool is status 101, as a panic in `main` would be.
    ExitCode::from(tool.join().unwrap_or(101))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::convert::Infallible;

    use garim_capture::{Device, DeviceFormat};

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

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    fn fps(value: u32) -> NonZeroU32 {
        NonZeroU32::new(value).unwrap()
    }

    #[test]
    fn parses_each_command() {
        assert_eq!(parse_args(&args("list")), Ok(Command::List));
        let open = |exclude: Option<&str>, rate| Command::Open {
            exclude: exclude.map(String::from),
            id: "ID".into(),
            size: size(1280, 720),
            rate,
        };
        assert_eq!(
            parse_args(&args("open ID 1280x720 30")),
            Ok(open(None, Rate::Fps(fps(30))))
        );
        assert_eq!(
            parse_args(&args("open ID 1280x720 max")),
            Ok(open(None, Rate::Max))
        );
        assert_eq!(
            parse_args(&args("open --exclude GARIM ID 1280x720 30")),
            Ok(open(Some("GARIM"), Rate::Fps(fps(30))))
        );
        assert_eq!(
            parse_args(&args("watch ID 640x480 15")),
            Ok(Command::Watch {
                id: "ID".into(),
                size: size(640, 480),
                fps: fps(15),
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
            "open ID 1280x720",
            "open ID 1280x720 30 extra",
            "open ID 1280x720 0",
            "open ID 1280x720 fastest",
            "open --exclude",
            "open --exclude GARIM ID 1280x720",
            "open --exclude GARIM --exclude ID 1280x720 30",
            "watch ID 1280x720",
            "watch ID 1280x720 max",
            "watch --exclude GARIM ID 1280x720 30",
            "open ID closest 1280x720 MJPEG",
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
            let line = ["open", "ID", size, "30"].map(String::from);
            assert!(parse_args(&line).is_err(), "accepted size {size:?}");
        }
    }

    #[test]
    fn error_lines_name_the_kind_and_the_recovery() {
        let error = StageError::capture(CaptureErrorKind::NotFound);
        assert_eq!(error_line(error), "error=NotFound recovery=WaitForDevice");
    }

    /// A camera system that counts every call: it lists `devices`, offers
    /// no format and opens nothing (`NotFound`, never `Permission`, so no
    /// retry loop sleeps).
    #[derive(Default)]
    struct Counting {
        devices: Vec<Device>,
        device_calls: Cell<u32>,
        format_calls: Cell<u32>,
        open_calls: Cell<u32>,
    }

    impl Counting {
        fn listing(id: &str) -> Self {
            Counting {
                devices: vec![Device {
                    id: DeviceId(id.to_owned()),
                    name: "Counting".to_owned(),
                }],
                ..Counting::default()
            }
        }

        fn calls(&self) -> u32 {
            self.device_calls.get() + self.format_calls.get() + self.open_calls.get()
        }
    }

    fn count(calls: &Cell<u32>) {
        calls.set(calls.get() + 1);
    }

    impl Capture for Counting {
        type Camera = Infallible;

        fn devices(&self) -> Result<Vec<Device>, StageError> {
            count(&self.device_calls);
            Ok(self.devices.clone())
        }

        fn formats(&self, _: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
            count(&self.format_calls);
            Ok(Vec::new())
        }

        fn open(
            &self,
            _: &DeviceId,
            _: CaptureRequest,
        ) -> Result<(Infallible, Vec<FrameReceiver>), StageError> {
            count(&self.open_calls);
            Err(StageError::capture(CaptureErrorKind::NotFound))
        }
    }

    fn tool(capture: Counting) -> Tool<Counting> {
        Tool {
            capture,
            diagnostics: |camera| match *camera {},
        }
    }

    fn run_with(tool: &Tool<Counting>, line: &str, consent: Option<&str>) -> Result<(), Failure> {
        run(&mut Vec::new(), tool, &args(line), consent.map(OsStr::new))
    }

    const GATED: [&str; 4] = [
        "open ID 1280x720 30",
        "open ID 1280x720 max",
        "open --exclude X ID 1280x720 30",
        "watch ID 1280x720 30",
    ];

    #[test]
    fn a_refused_command_makes_no_call_into_the_backend() {
        let consents = [
            None,
            Some(""),
            Some("1"),
            Some("the-developer-is-present "),
            Some(" the-developer-is-present"),
            Some("The-Developer-Is-Present"),
            Some("the-developer-is-presen"),
            Some("the-developer-is-present\n"),
        ];
        for line in GATED.into_iter().chain(["frobnicate"]) {
            for consent in consents {
                let tool = tool(Counting::listing("ID"));
                let failure = run_with(&tool, line, consent).unwrap_err();
                assert_eq!(failure.exit_status(), 2, "{line:?} with {consent:?}");
                assert_eq!(tool.capture.calls(), 0, "{line:?} with {consent:?}");
            }
        }
    }

    #[test]
    fn the_exact_value_reaches_the_backend() {
        for line in ["open ID 1280x720 30", "watch ID 1280x720 30"] {
            let tool = tool(Counting::default());
            let failure = run_with(&tool, line, Some(CONSENT_VALUE)).unwrap_err();
            assert_eq!(failure.exit_status(), 6, "{line:?}");
            assert!(tool.capture.calls() >= 1, "{line:?}");
        }
    }

    #[test]
    fn an_open_with_the_value_is_refused_only_by_the_injected_backend() {
        let tool = tool(Counting::listing("ID"));
        let failure = run_with(&tool, "open ID 1280x720 30", Some(CONSENT_VALUE)).unwrap_err();
        assert!(matches!(failure, Failure::Capture { step: "open", .. }));
        assert_eq!(failure.exit_status(), 5);
        assert!(tool.capture.device_calls.get() >= 1);
        assert_eq!(tool.capture.open_calls.get(), 1);
    }

    #[test]
    fn open_max_with_the_value_asks_the_injected_backend_for_formats() {
        let tool = tool(Counting::listing("ID"));
        let failure = run_with(&tool, "open ID 1280x720 max", Some(CONSENT_VALUE)).unwrap_err();
        assert!(matches!(failure, Failure::Device(_)));
        assert_eq!(failure.exit_status(), 6);
        assert_eq!(tool.capture.format_calls.get(), 1);
    }

    #[test]
    fn list_needs_no_variable() {
        let tool = tool(Counting::default());
        let mut out = Vec::new();
        assert!(run(&mut out, &tool, &args("list"), None).is_ok());
        assert!(tool.capture.calls() >= 1);
        let out = String::from_utf8(out).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 2, "{out}");
        assert!(lines[0].starts_with("start=devices "), "{out}");
        assert!(lines[1].starts_with("done=devices "), "{out}");
        assert!(!out.contains("index="), "{out}");
    }

    #[test]
    fn the_variable_and_value_are_the_ones_the_runner_checks() {
        assert_eq!(CONSENT_VARIABLE, "GARIM_OPEN_REAL_CAMERA");
        let runner = include_str!("../../../scripts/run_spike_s3_linux.sh");
        let check = format!("\"${{{CONSENT_VARIABLE}-}}\" = \"{CONSENT_VALUE}\"");
        assert!(runner.contains(&check), "the runner lacks {check}");
    }

    #[test]
    fn the_refusal_names_the_variable_and_not_the_value() {
        for line in GATED {
            let tool = tool(Counting::listing("ID"));
            let mut err = Vec::new();
            run_with(&tool, line, None)
                .unwrap_err()
                .report(&mut err)
                .unwrap();
            let err = String::from_utf8(err).unwrap();
            assert!(err.contains(CONSENT_VARIABLE), "{err}");
            assert!(!err.contains(CONSENT_VALUE), "{err}");
        }
    }

    #[test]
    fn diagnostics_print_each_refusal_under_its_own_key() {
        let seen = |(): &()| {
            Some(Diagnostics {
                active: garim_capture::ActiveFormat {
                    size: size(64, 16),
                    code: *b"MJPG",
                    min_fps: 30.0,
                    max_fps: 30.0,
                },
                requested_code: *b"MJPG",
                last_buffer_code: None,
                last_matrix: None,
                pool_drops: 1,
                late_drops: 2,
                unknown_code: 3,
                out_of_bounds: 4,
                flagged: 5,
                undecoded: 6,
            })
        };
        let mut out = Vec::new();
        print_diagnostics(&mut out, &(), seen).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.ends_with(
                "refused_unknown_code=3\nrefused_out_of_bounds=4\nrefused_flagged=5\nrefused_undecoded=6\n"
            ),
            "{out}"
        );
    }
}
