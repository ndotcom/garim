// SPDX-License-Identifier: GPL-3.0-or-later
//! This system's roles of the test helper binary `capture-helper`, for the
//! integration tests that need a capture process (ADR-0032). Never
//! packaged; compiled only with the test-only feature `helper`.
//!
//! A host role starts the helper again as its capture child, through the
//! backend, inside its kill-on-close job: the child ends when its host
//! ends, however it ends. A child role puts `harden`'s two settings in
//! force itself (the helper does not run `garim-app`'s `main`), except the
//! unhardened one, and captures from the fake system. Each role writes
//! fixed lines: never a name, a path or a handle. Every wait is bounded.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{
    CaptureErrorKind, CaptureGeneration, CaptureTime, FrameBuffer, FrameSize, PixelFormat, Stage,
    StageError,
};

use super::super::capture_now;
use super::backend::WindowsBackend;
use super::channel::QueueSender;
use super::enter::{run_with, take};
use super::memory::Direction;
use super::spawn::{Hooks, TOKEN_ARGUMENT, Token, job};
use super::sys;
use crate::capture::{Capture, CaptureRequest, WhenGone};
use crate::convert::{ColourRange, Plane, SourcePicture, SourcePlanes};
use crate::process::child::EXIT_REFUSED;
use crate::process::fake::{FakeListing, FakeSystem};
use crate::process::hardening::{WINDOWS_ERROR_MODE, WINDOWS_FAULT_REPORTING_FLAGS};
use crate::process::host::ProcessCapture;
use crate::process::reader::ask_to_open;
use crate::process::records::{Decoded, Decoder, Record};
use crate::process::ring::{Peek, Reader, Writer, init};
use crate::process::seams::{Backend, Exited, Receiver, Region, Sender, Started, Wake};

/// The host's first record from its child was `Opened`.
pub const FIRST_OPENED: &str = "host: first record opened";
/// The host's first record from its child was another.
pub const FIRST_OTHER: &str = "host: first record of another kind";
/// The child sent no record.
pub const FIRST_NONE: &str = "host: no record";
/// The child ended within the bound.
pub const CHILD_ENDED: &str = "child: ended";
/// The child did not end within the bound (it was then terminated).
pub const CHILD_LIVES: &str = "child: still runs";
/// The host read the slot its child was killed inside as torn.
pub const TORN: &str = "host: the slot is torn";
/// The host read that slot as something else.
pub const NOT_TORN: &str = "host: the slot is not torn";
/// The host's receiver said the peer is gone.
pub const PEER_GONE: &str = "host: the peer is gone";
/// Every frame came in order, up to the last.
pub const IN_ORDER: &str = "host: frames in order to the last";
/// A frame came out of order.
pub const OUT_OF_ORDER: &str = "host: a frame out of order";
/// A receiver's wait timed out.
pub const STREAM_TIMED_OUT: &str = "host: a wait timed out";
/// The stream failed with `Other`.
pub const STREAM_FAILED_OTHER: &str = "host: the stream failed with Other";
/// The stream failed with another kind.
pub const STREAM_FAILED: &str = "host: the stream failed otherwise";
/// The first start failed to make the job.
pub const JOB_FIRST_FAILED: &str = "host: the first start failed";
/// The first start succeeded.
pub const JOB_FIRST_STARTED: &str = "host: the first start succeeded";
/// The second start succeeded.
pub const JOB_SECOND_STARTED: &str = "host: the second start succeeded";
/// The second start failed.
pub const JOB_SECOND_FAILED: &str = "host: the second start failed";
/// A role could not be carried out.
pub const ROLE_FAILED: &str = "role: failed";

/// The line that gives a child's exit code.
pub fn exit_line(code: u32) -> String {
    format!("child exit {code}")
}

/// One long, finite wait.
const LONG: Duration = Duration::from_secs(30);
/// The frames the stress child publishes.
const FRAMES: u32 = 10_000;
/// The start's value the host roles write into the ring.
const START: u64 = 0x5EED;

/// Any failure of a role's own steps; the role says [`ROLE_FAILED`].
struct Failed;

fn say(out: &mut dyn Write, line: &str) {
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn ended(out: &mut dyn Write, outcome: Result<(), Failed>) -> ExitCode {
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failed) => {
            say(out, ROLE_FAILED);
            ExitCode::FAILURE
        }
    }
}

fn size() -> Result<FrameSize, Failed> {
    FrameSize::new(64, 48).map_err(|_| Failed)
}

fn fps() -> Result<NonZeroU32, Failed> {
    NonZeroU32::new(30).ok_or(Failed)
}

/// The backend whose children run `role`.
fn backend(role: &str, hooks: Hooks) -> WindowsBackend {
    WindowsBackend::with(vec![OsString::from(format!("--role={role}"))], hooks)
}

fn first_arg(args: &[String]) -> Result<&str, Failed> {
    args.first().map(String::as_str).ok_or(Failed)
}

// --- child roles ---

/// Puts `harden`'s settings in force and runs the capture mode over
/// `system`; ends the process with its code.
fn child(args: &[String], system: &FakeSystem, hooks: Hooks) -> ! {
    let hardened =
        sys::set_hardening(WINDOWS_ERROR_MODE, Some(WINDOWS_FAULT_REPORTING_FLAGS)).is_ok();
    let token = args
        .first()
        .and_then(|arg| arg.strip_prefix(TOKEN_ARGUMENT));
    let Some(token) = token else {
        sys::end_this_process(EXIT_REFUSED)
    };
    sys::end_this_process(run_with(system, OsStr::new(token), hardened, hooks))
}

/// A child that opens the fake camera and sends nothing.
pub fn child_silent(args: &[String], _out: &mut dyn Write) -> ExitCode {
    child(args, &FakeSystem::new(), Hooks::NONE)
}

/// A child whose main thread panics inside the camera's open: 3.
pub fn child_open_panics(args: &[String], _out: &mut dyn Write) -> ExitCode {
    child(args, &FakeSystem::new().panicking_open(), Hooks::NONE)
}

/// A child that parks its main thread after its watch on the host began.
pub fn child_hang(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let hooks = Hooks {
        hang_before_run: true,
        ..Hooks::NONE
    };
    child(args, &FakeSystem::new(), hooks)
}

/// A child that is not hardened and says it is: its own check refuses, 2.
pub fn child_unhardened(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let _ = sys::set_hardening(0, None);
    let token = args
        .first()
        .and_then(|arg| arg.strip_prefix(TOKEN_ARGUMENT));
    let Some(token) = token else {
        sys::end_this_process(EXIT_REFUSED)
    };
    let code = run_with(&FakeSystem::new(), OsStr::new(token), true, Hooks::NONE);
    sys::end_this_process(code)
}

/// A child whose capture thread panics, caught as the in-process owner
/// catches it and told to the receivers as `Other`: 4.
pub fn child_capture_panics(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let system = FakeSystem::new();
    let capturing = system.clone();
    let _ = thread::Builder::new().spawn(move || {
        capturing.wait_opens(1);
        if catch_unwind(AssertUnwindSafe(|| {
            panic!("the capture thread panics, as scripted")
        }))
        .is_err()
        {
            capturing.fail(StageError::capture(CaptureErrorKind::Other));
        }
    });
    child(args, &system, Hooks::NONE)
}

/// A picture of `size` whose first pixel's three colour bytes carry `n`.
fn numbered(bytes: &mut [u8], n: u32) {
    if let (Some(first), Some(number)) = (bytes.get_mut(..3), n.to_le_bytes().get(..3)) {
        first.copy_from_slice(number);
    }
}

fn deliver(system: &FakeSystem, size: FrameSize, bytes: &[u8]) {
    let picture = SourcePicture {
        size,
        planes: SourcePlanes::Bgra(Plane {
            bytes,
            stride: size.width() as usize * 4,
        }),
        range: ColourRange::Limited,
        matrix: None,
    };
    system.deliver(&picture, capture_now());
}

/// A child that publishes [`FRAMES`] numbered frames, then the last again
/// now and then (a frame may be dropped when no slot is free) for up to
/// a minute.
pub fn child_frames(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let system = FakeSystem::new();
    let feeding = system.clone();
    if let Ok(size) = size() {
        let _ = thread::Builder::new().spawn(move || {
            let mut bytes = vec![0_u8; size.width() as usize * size.height() as usize * 4];
            feeding.wait_opens(1);
            for n in 1..=FRAMES {
                numbered(&mut bytes, n);
                deliver(&feeding, size, &bytes);
            }
            let until = Instant::now() + 2 * LONG;
            while Instant::now() < until {
                deliver(&feeding, size, &bytes);
                thread::park_timeout(Duration::from_millis(20));
            }
        });
    }
    child(args, &system, Hooks::NONE)
}

/// A child that publishes three frames and then ends itself at once.
pub fn child_dies(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let system = FakeSystem::new();
    let feeding = system.clone();
    if let Ok(size) = size() {
        let _ = thread::Builder::new().spawn(move || {
            let mut bytes = vec![0_u8; size.width() as usize * size.height() as usize * 4];
            feeding.wait_opens(1);
            for n in 1..=3 {
                numbered(&mut bytes, n);
                deliver(&feeding, size, &bytes);
            }
            sys::end_this_process(9)
        });
    }
    child(args, &system, Hooks::NONE)
}

/// A child that stops inside a publish, after the slot's words and before
/// its even sequence number, tells its host so, and parks.
pub fn child_torn(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let _ = sys::set_hardening(WINDOWS_ERROR_MODE, Some(WINDOWS_FAULT_REPORTING_FLAGS));
    let token = args
        .first()
        .and_then(|arg| arg.strip_prefix(TOKEN_ARGUMENT));
    let Some(token) = token.and_then(|token| Token::parse(OsStr::new(token))) else {
        sys::end_this_process(EXIT_REFUSED)
    };
    let (Ok(taken), Ok(size)) = (take(&token), size()) else {
        sys::end_this_process(EXIT_REFUSED)
    };
    let region = Arc::new(taken.region);
    let mut sender = QueueSender::new(
        Arc::clone(&region),
        Direction::ToHost,
        Arc::new(taken.to_host),
    );
    let (Some(mut writer), Ok(buffer)) = (
        Writer::new(region.words(), size, START),
        FrameBuffer::new(PixelFormat::Bgra8, size),
    ) else {
        sys::end_this_process(EXIT_REFUSED)
    };
    let frame = buffer.frame(CaptureGeneration::next(), 0, capture_now());
    let _ = writer.publish_with(
        &frame,
        1,
        || {},
        || {
            let _ = sender.put(
                &Record::Log {
                    code: 0x0100,
                    numbers: [0; 3],
                }
                .encode(),
            );
            loop {
                thread::park();
            }
        },
    );
    sys::end_this_process(EXIT_REFUSED)
}

// --- host roles ---

fn started(backend: &WindowsBackend, size: FrameSize) -> Result<Started<WindowsBackend>, Failed> {
    backend
        .start(size, &|words| init(words, size, START))
        .map_err(|_| Failed)
}

/// Starts a child in the role named by the first argument, asks it to open
/// the fake camera, says its first record, ends it by dropping the sender
/// two seconds after `Opened` when it has not ended by itself, and says
/// its exit code.
pub fn host_code(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let size = size()?;
        let Started {
            sender,
            mut receiver,
            mut wake,
            child,
            ..
        } = started(&backend(first_arg(args)?, Hooks::NONE), size)?;
        let mut sender = Some(sender);
        if let Some(sender) = sender.as_mut() {
            let _ = ask_to_open(sender, START, &FakeSystem::device(), (size, fps()?));
        }
        let deadline = Instant::now() + LONG;
        let (mut first, mut opened_at) = (FIRST_NONE, None::<Instant>);
        let mut decoder = Decoder::default();
        loop {
            match decoder.next(|into| receiver.take(into).ok()) {
                Decoded::Record(record) => {
                    if first == FIRST_NONE {
                        first = if matches!(record, Record::Opened { .. }) {
                            opened_at = Some(Instant::now());
                            FIRST_OPENED
                        } else {
                            FIRST_OTHER
                        };
                    }
                }
                Decoded::PeerEnded | Decoded::Malformed => break,
                Decoded::Nothing => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    if opened_at.is_some_and(|at| at.elapsed() > Duration::from_secs(2)) {
                        sender = None;
                    }
                    let _ = wake.wait(Duration::from_millis(100));
                }
            }
        }
        drop(sender);
        say(out, first);
        say_end(out, &*child, receiver.peer().process());
        Ok(())
    })();
    ended(out, outcome)
}

/// Waits for `child` up to the bound and says how it ended.
fn say_end(out: &mut dyn Write, child: &dyn Exited, process: &sys::Owned) {
    if child.wait(LONG) {
        say(out, CHILD_ENDED);
        if let Some(code) = sys::exit_code(process) {
            say(out, &exit_line(code));
        }
    } else {
        say(out, CHILD_LIVES);
        child.terminate();
    }
}

fn kind(error: &StageError) -> Option<CaptureErrorKind> {
    match error.stage {
        Stage::Capture(kind) => Some(kind),
        _ => None,
    }
}

/// Opens the fake camera through the capture process, its child in the
/// role named by the first argument, and says what the receiver got: for
/// `windows-child-frames`, whether the numbered frames came in order up to
/// the last; for the others, the first timeout or error.
pub fn host_stream(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let role = first_arg(args)?;
        let size = size()?;
        let capture = ProcessCapture::new(
            backend(role, Hooks::NONE),
            FakeListing::new(),
            Arc::new(capture_now),
            Duration::from_secs(15),
        );
        let request = CaptureRequest {
            output_size: size,
            fps: fps()?,
            consumers: NonZeroU8::MIN,
            when_gone: WhenGone::NotFound,
        };
        let (camera, mut receivers) = capture
            .open(&FakeSystem::device(), request)
            .map_err(|_| Failed)?;
        let receiver = receivers.first_mut().ok_or(Failed)?;
        let deadline = Instant::now() + 2 * LONG;
        let mut last = 0_u32;
        let mut timed_out = false;
        while Instant::now() < deadline {
            match receiver.next_frame(Duration::from_secs(1)) {
                Ok(pooled) if role == "windows-child-frames" => {
                    let (bytes, _) = pooled.frame().plane();
                    let n = bytes
                        .get(..3)
                        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], 0]));
                    if n <= last {
                        say(out, OUT_OF_ORDER);
                        break;
                    }
                    last = n;
                    if n == FRAMES {
                        say(out, IN_ORDER);
                        break;
                    }
                }
                Ok(_) => {}
                Err(error) if kind(&error) == Some(CaptureErrorKind::Timeout) => {
                    if !timed_out {
                        say(out, STREAM_TIMED_OUT);
                        timed_out = true;
                    }
                    if role == "windows-child-silent" {
                        break;
                    }
                }
                Err(error) => {
                    let other = kind(&error) == Some(CaptureErrorKind::Other);
                    say(
                        out,
                        if other {
                            STREAM_FAILED_OTHER
                        } else {
                            STREAM_FAILED
                        },
                    );
                    break;
                }
            }
        }
        drop(camera);
        Ok(())
    })();
    ended(out, outcome)
}

/// Starts a child that stops inside a publish, terminates it once it said
/// so, and says how the ring's slot reads and what the receiver says next.
pub fn host_torn(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let size = size()?;
        let Started {
            region,
            sender,
            mut receiver,
            mut wake,
            child,
        } = started(&backend("windows-child-torn", Hooks::NONE), size)?;
        let deadline = Instant::now() + LONG;
        let mut decoder = Decoder::default();
        let mut told = false;
        while !told && Instant::now() < deadline {
            match decoder.next(|into| receiver.take(into).ok()) {
                Decoded::Record(_) => told = true,
                Decoded::Nothing => {
                    let _ = wake.wait(Duration::from_millis(100));
                }
                Decoded::PeerEnded | Decoded::Malformed => break,
            }
        }
        child.terminate();
        if !child.wait(LONG) {
            return Err(Failed);
        }
        let reader = Reader::new(region.words(), size).ok_or(Failed)?;
        let peek = reader.peek(0, CaptureTime::from_duration(Duration::ZERO), &capture_now);
        say(out, if peek == Peek::Torn { TORN } else { NOT_TORN });
        let mut into = [0_u8; 64];
        if receiver.take(&mut into).is_err() {
            say(out, PEER_GONE);
        }
        drop(sender);
        Ok(())
    })();
    ended(out, outcome)
}

/// Two starts in one process whose first making of the job fails.
pub fn host_job_fails(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let size = size()?;
        let hooks = Hooks {
            job_fails_once: true,
            ..Hooks::NONE
        };
        let backend = backend("windows-child-hang", hooks);
        for (failed, succeeded) in [
            (JOB_FIRST_FAILED, JOB_FIRST_STARTED),
            (JOB_SECOND_FAILED, JOB_SECOND_STARTED),
        ] {
            match started(&backend, size) {
                Ok(started) => {
                    say(out, succeeded);
                    started.child.terminate();
                }
                Err(Failed) => say(out, failed),
            }
        }
        Ok(())
    })();
    ended(out, outcome)
}

/// Starts a hanging child, says its process id and the job's handle value,
/// and holds both until its standard input ends.
pub fn host_hold(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let started = started(&backend("windows-child-hang", Hooks::NONE), size()?)?;
        let job = job(&Hooks::NONE).map_err(|_| Failed)?;
        say(
            out,
            &format!("pid {}", sys::process_id(started.receiver.peer().process())),
        );
        say(out, &format!("job {}", job.value()));
        let _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
        drop(started);
        Ok(())
    })();
    ended(out, outcome)
}

/// Kills the process it holds when dropped.
struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn number_after(line: &str, prefix: &str) -> Option<u64> {
    line.strip_prefix(prefix)?.parse().ok()
}

/// Starts a host holding a hanging child, then kills the host: with
/// `job-ends` the job closes with it; with `host-dies` this role first
/// takes a duplicate of the job, so only the child's own watch can end
/// it. Says whether and how the child ended.
pub fn outer(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let keep_job = first_arg(args)? == "host-dies";
        let exe = std::env::current_exe().map_err(|_| Failed)?;
        let mut host = Killed(
            Command::new(exe)
                .arg("--role=windows-host-hold")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|_| Failed)?,
        );
        let lines = BufReader::new(host.0.stdout.take().ok_or(Failed)?).lines();
        let (mut pid, mut job_value) = (None, None);
        for line in lines.map_while(Result::ok) {
            pid = pid.or_else(|| number_after(&line, "pid "));
            job_value = job_value.or_else(|| number_after(&line, "job "));
            if pid.is_some() && job_value.is_some() {
                break;
            }
        }
        let pid = u32::try_from(pid.ok_or(Failed)?).map_err(|_| Failed)?;
        let child = sys::open_process(pid, sys::WATCH_AND_QUERY).map_err(|_| Failed)?;
        let kept = if keep_job {
            let host_process =
                sys::open_process(host.0.id(), sys::DUPLICATE_HANDLES).map_err(|_| Failed)?;
            Some(sys::take_from(&host_process, job_value.ok_or(Failed)?).map_err(|_| Failed)?)
        } else {
            None
        };
        drop(host);
        let watch = super::spawn::ProcessWatch::new(child);
        say_end(out, &watch, watch.process());
        drop(kept);
        Ok(())
    })();
    ended(out, outcome)
}
