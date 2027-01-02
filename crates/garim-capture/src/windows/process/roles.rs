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
//! fixed lines: never a name, a path or a handle. Every wait is bounded,
//! and a host role that needs its child to have taken its handles waits
//! for the child's ready record first.

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read as _, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::os::windows::io::AsRawHandle;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{
    CaptureErrorKind, CaptureGeneration, CaptureTime, FrameBuffer, FrameSize, PixelFormat, Stage,
    StageError,
};

use super::super::capture_now;
use super::backend::{READY_BOUND, WindowsBackend};
use super::channel::{QueueReceiver, QueueSender};
use super::enter::{run_with, take};
use super::memory::{Direction, region_bytes};
use super::spawn::{Hooks, ProcessWatch, READY_LOG_CODE, TOKEN_ARGUMENT, Token, job};
use super::sys;
use crate::capture::{Capture, CaptureRequest, WhenGone};
use crate::convert::{ColourRange, Plane, SourcePicture, SourcePlanes};
use crate::process::child::{EXIT_REFUSED, Ender};
use crate::process::fake::{FakeListing, FakeSystem};
use crate::process::hardening::{WINDOWS_ERROR_MODE, WINDOWS_FAULT_REPORTING_FLAGS};
use crate::process::host::ProcessCapture;
use crate::process::reader::ask_to_open;
use crate::process::records::{Decoded, Decoder, Record};
use crate::process::ring::{CopyOutcome, Peek, Reader, Writer, init};
use crate::process::seams::{Backend, Exited, Receiver, Region, Sender, Started, Wake};

/// The host's first record from its child was `Opened`.
pub const FIRST_OPENED: &str = "host: first record opened";
/// The host's first record from its child was another.
pub const FIRST_OTHER: &str = "host: first record of another kind";
/// The child sent no record.
pub const FIRST_NONE: &str = "host: no record";
/// The host read at least one record and then the peer's end.
pub const RECORDS_THEN_END: &str = "host: records, then the peer's end";
/// The child ended within the bound.
pub const CHILD_ENDED: &str = "child: ended";
/// The child did not end within the bound (it was then terminated).
pub const CHILD_LIVES: &str = "child: still runs";
/// The child did not say it was ready within the bound.
pub const CHILD_NOT_READY: &str = "child: not ready";
/// The copy of the slot the child was killed inside reads torn.
pub const COPY_TORN: &str = "host: the lapped slot copies torn";
/// That copy read otherwise.
pub const COPY_NOT_TORN: &str = "host: the lapped slot copies whole";
/// The peek gave the last whole publication, not the torn one.
pub const PEEK_LAST_WHOLE: &str = "host: the peek gives the last whole publication";
/// The peek gave anything else.
pub const PEEK_OTHER: &str = "host: the peek gives something else";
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
/// Every wrong token was refused with 2.
pub const ALL_TOKENS_REFUSED: &str = "host: every wrong token was refused with 2";
/// The exit code the dropped-watch role terminates its child with: one
/// no other path gives.
pub const DROPPED_WATCH_EXIT: u32 = 6;
/// The child was in the host's job.
pub const IN_OUR_JOB: &str = "host: the child is in our job";
/// The child was not in the host's job.
pub const NOT_IN_OUR_JOB: &str = "host: the child is not in our job";
/// The inheritable pipe reached its end while the child lived.
pub const PIPE_ENDED: &str = "host: the pipe reached its end";
/// The inheritable pipe stayed open while the child lived.
pub const PIPE_OPEN: &str = "host: the pipe stayed open";
/// A role could not be carried out.
pub const ROLE_FAILED: &str = "role: failed";

/// The line that gives a child's exit code.
pub fn exit_line(code: u32) -> String {
    format!("child exit {code}")
}

/// The line that gives a wrong token's case and its child's exit code.
fn case_line(case: usize, code: Option<u32>) -> String {
    format!("host: token case {case} exit {code:?}")
}

/// One long, finite wait.
const LONG: Duration = Duration::from_secs(30);
/// The frames the stress child publishes.
const FRAMES: u32 = 10_000;
/// The start's value the host roles write into the ring.
const START: u64 = 0x5EED;
/// The ring's length the wrong-token cases' section is made for.
const TOKEN_RING_WORDS: usize = 64;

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

fn token_text(args: &[String]) -> Option<&str> {
    args.first()
        .and_then(|arg| arg.strip_prefix(TOKEN_ARGUMENT))
}

// --- child roles ---

fn harden() -> bool {
    sys::set_hardening(WINDOWS_ERROR_MODE, Some(WINDOWS_FAULT_REPORTING_FLAGS)).is_ok()
}

/// Puts `harden`'s settings in force and runs the capture mode over
/// `system`; ends the process with its code.
fn child(args: &[String], system: &FakeSystem, hooks: Hooks) -> ! {
    let hardened = harden();
    let Some(token) = token_text(args) else {
        sys::end_this_process(EXIT_REFUSED)
    };
    let ender = Ender::new(Arc::new(sys::end_this_process));
    ender.end(run_with(system, OsStr::new(token), hardened, hooks, &ender))
}

/// A child that opens the fake camera and sends nothing.
pub fn child_silent(args: &[String], _out: &mut dyn Write) -> ExitCode {
    child(args, &FakeSystem::new(), Hooks::NONE)
}

/// A child whose main thread panics inside the camera's open: 3.
pub fn child_open_panics(args: &[String], _out: &mut dyn Write) -> ExitCode {
    child(args, &FakeSystem::new().panicking_open(), Hooks::NONE)
}

/// A child that says it is ready and parks its main thread after its watch
/// on the host began: only its watch (or the job) can end it.
pub fn child_hang(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let hooks = Hooks {
        hang_before_run: true,
        ..Hooks::NONE
    };
    child(args, &FakeSystem::new(), hooks)
}

/// A child that says it is ready and parks its main thread before its
/// watch on the host starts: only the job (or a terminate) can end it.
pub fn child_park(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let hooks = Hooks {
        park_before_watch: true,
        ..Hooks::NONE
    };
    child(args, &FakeSystem::new(), hooks)
}

/// A child that is not hardened and says it is: its own check refuses, 2.
pub fn child_unhardened(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let _ = sys::set_hardening(0, None);
    let Some(token) = token_text(args) else {
        sys::end_this_process(EXIT_REFUSED)
    };
    let ender = Ender::new(Arc::new(sys::end_this_process));
    let code = run_with(
        &FakeSystem::new(),
        OsStr::new(token),
        true,
        Hooks::NONE,
        &ender,
    );
    ender.end(code)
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

/// Writes `n` into the first pixel's three colour bytes.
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

fn picture_bytes(size: FrameSize) -> Vec<u8> {
    vec![0_u8; size.width() as usize * size.height() as usize * 4]
}

/// A child that publishes [`FRAMES`] numbered frames, then the last again
/// every 20 ms (a frame is dropped when no slot is free) for up to a
/// minute.
pub fn child_frames(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let system = FakeSystem::new();
    let feeding = system.clone();
    if let Ok(size) = size() {
        let _ = thread::Builder::new().spawn(move || {
            let mut bytes = picture_bytes(size);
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

/// A child that ends itself at once, but only after a frame of its is in
/// the ring (so `Opened` went out before it): its feeder maps the same
/// section once more (the child may take its handles twice) and looks at
/// the ring after each frame it gives, for up to 30 s.
pub fn child_dies(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let system = FakeSystem::new();
    let feeding = system.clone();
    let token = token_text(args).and_then(|token| Token::parse(OsStr::new(token)));
    if let (Some(token), Ok(size)) = (token, size()) {
        let _ = thread::Builder::new().spawn::<_, ()>(move || {
            let Ok(taken) = take(&token) else {
                sys::end_this_process(EXIT_REFUSED)
            };
            let mut bytes = picture_bytes(size);
            feeding.wait_opens(1);
            let until = Instant::now() + LONG;
            for n in 1.. {
                numbered(&mut bytes, n);
                deliver(&feeding, size, &bytes);
                let published = Reader::new(taken.region.words(), size).is_some_and(|reader| {
                    matches!(
                        reader.peek(0, CaptureTime::from_duration(Duration::ZERO), &capture_now),
                        Peek::Ready { .. }
                    )
                });
                if published || Instant::now() >= until {
                    break;
                }
                thread::park_timeout(Duration::from_millis(10));
            }
            sys::end_this_process(9)
        });
    }
    child(args, &system, Hooks::NONE)
}

/// A child that publishes 1, 2 and 3, then stops inside the publish of 4
/// (in the slot of 1, which it laps), after the slot's words and before its
/// even sequence number, tells its host so, and parks.
pub fn child_torn(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let _ = harden();
    let Some(token) = token_text(args).and_then(|token| Token::parse(OsStr::new(token))) else {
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
    let generation = CaptureGeneration::next();
    for n in 1..=3 {
        if !writer.publish(&buffer.frame(generation, n, capture_now()), 1, || {}) {
            sys::end_this_process(EXIT_REFUSED)
        }
    }
    let fourth = buffer.frame(generation, 4, capture_now());
    let _ = writer.publish_with(
        &fourth,
        1,
        || {},
        || {
            let _ = sender.put(
                &Record::Log {
                    code: READY_LOG_CODE,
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
        .start(size, &|words| init(words, size, START), &|| true)
        .map_err(|_| Failed)
}

/// Waits up to the bound for the child's ready record; false at the bound
/// or at the channel's end.
fn wait_ready(receiver: &mut QueueReceiver, wake: &mut impl Wake) -> bool {
    let deadline = Instant::now() + LONG;
    let mut decoder = Decoder::default();
    while Instant::now() < deadline {
        match decoder.next(|into| receiver.take(into).ok()) {
            Decoded::Record(Record::Log { code, .. }) if code == READY_LOG_CODE => return true,
            Decoded::Record(_) => {}
            Decoded::Nothing => {
                let _ = wake.wait(Duration::from_millis(100));
            }
            Decoded::PeerEnded | Decoded::Malformed => return false,
        }
    }
    false
}

/// Starts a child in `role` and waits for its ready record; says
/// [`CHILD_NOT_READY`] and fails at the bound.
fn started_ready(out: &mut dyn Write, role: &str) -> Result<Started<WindowsBackend>, Failed> {
    let mut started = started(&backend(role, Hooks::NONE), size()?)?;
    if wait_ready(&mut started.receiver, &mut started.wake) {
        Ok(started)
    } else {
        say(out, CHILD_NOT_READY);
        started.child.terminate();
        Err(Failed)
    }
}

/// Starts a child in the role named by the first argument, asks it to open
/// the fake camera, says its first record, ends it by dropping the sender
/// two seconds after `Opened` when it has not ended by itself, says
/// whether records came before the peer's end, and says its exit code.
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
        let (mut first, mut opened_at, mut records) = (FIRST_NONE, None::<Instant>, 0_u32);
        let mut decoder = Decoder::default();
        loop {
            match decoder.next(|into| receiver.take(into).ok()) {
                Decoded::Record(record) => {
                    records += 1;
                    if first == FIRST_NONE {
                        first = if matches!(record, Record::Opened { .. }) {
                            opened_at = Some(Instant::now());
                            FIRST_OPENED
                        } else {
                            FIRST_OTHER
                        };
                    }
                }
                Decoded::PeerEnded => {
                    if records > 0 {
                        say(out, RECORDS_THEN_END);
                    }
                    break;
                }
                Decoded::Malformed => break,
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
            READY_BOUND,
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

/// Starts a child that laps its own publication 1 and stops inside it,
/// terminates the child once it said so, and says how the lapped slot
/// copies, what the peek gives and what the receiver says next.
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
        if !wait_ready(&mut receiver, &mut wake) {
            say(out, CHILD_NOT_READY);
            child.terminate();
            return Err(Failed);
        }
        child.terminate();
        if !child.wait(LONG) {
            return Err(Failed);
        }
        let reader = Reader::new(region.words(), size).ok_or(Failed)?;
        let peek = reader.peek(0, CaptureTime::from_duration(Duration::ZERO), &capture_now);
        let last_whole = matches!(peek, Peek::Ready { n: 3, .. });
        say(
            out,
            if last_whole {
                PEEK_LAST_WHOLE
            } else {
                PEEK_OTHER
            },
        );
        let mut copy = FrameBuffer::new(PixelFormat::Bgra8, size).map_err(|_| Failed)?;
        let torn = reader.copy(1, &mut copy.frame_mut()) == CopyOutcome::Torn;
        say(out, if torn { COPY_TORN } else { COPY_NOT_TORN });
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
        let backend = backend("windows-child-park", hooks);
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

/// Starts a child in the role named by the first argument (one that says
/// it is ready and parks), waits for its ready record, says its process id
/// and the job's handle value, and holds both until its standard input
/// ends.
pub fn host_hold(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let started = started_ready(out, first_arg(args)?)?;
        let job = job(&Hooks::NONE).map_err(|_| Failed)?;
        let pid = sys::process_id(started.receiver.peer().process());
        say(out, &format!("pid {pid}"));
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

/// Starts a host holding a ready, parked child, then kills the host. With
/// `job-ends` the child parked before its watch on the host started, so
/// only the job can end it. With `host-dies` the child's watch runs and
/// this role first takes a duplicate of the job, so only the watch can.
/// Says whether and how the child ended.
pub fn outer(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let keep_job = first_arg(args)? == "host-dies";
        let child_role = if keep_job {
            "windows-child-hang"
        } else {
            "windows-child-park"
        };
        let exe = std::env::current_exe().map_err(|_| Failed)?;
        let mut host = Killed(
            Command::new(exe)
                .arg("--role=windows-host-hold")
                .arg(child_role)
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
        let watch = ProcessWatch::new(child);
        say_end(out, &watch, watch.process());
        drop(kept);
        Ok(())
    })();
    ended(out, outcome)
}

/// Starts this helper as a child with each of a list of wrong tokens (a
/// real section, real events and a mutex of this process behind the
/// handle values) and says whether every one exited with 2.
pub fn host_bad_tokens(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let bytes = region_bytes(TOKEN_RING_WORDS).ok_or(Failed)?;
        let section = sys::section(bytes).map_err(|_| Failed)?;
        let events = [sys::event(), sys::event(), sys::event()];
        let [Ok(frame), Ok(to_child), Ok(to_host)] = events else {
            return Err(Failed);
        };
        let mutex = sys::mutex().map_err(|_| Failed)?;
        let good = Token {
            host: std::process::id(),
            section: section.value(),
            frame: frame.value(),
            to_child: to_child.value(),
            to_host: to_host.value(),
            section_bytes: bytes as u64,
            ring_words: TOKEN_RING_WORDS as u64,
        };
        let too_small = region_bytes(TOKEN_RING_WORDS * 64).ok_or(Failed)?;
        let good_text = good.value();
        let cases = [
            String::new(),
            good_text.replacen("w1,", "w1,abc,", 1),
            Token { host: 1, ..good }.value(),
            Token {
                section: frame.value(),
                ..good
            }
            .value(),
            Token {
                to_host: mutex.value(),
                ..good
            }
            .value(),
            Token {
                section_bytes: too_small as u64,
                ring_words: (TOKEN_RING_WORDS * 64) as u64,
                ..good
            }
            .value(),
            format!("{good_text},1"),
            good_text.replacen("w1,", "w2,", 1),
            good_text.replacen("w1,", "w1,+", 1),
            format!("{good_text}0000000000000000000000"),
            Token {
                host: u32::MAX,
                ..good
            }
            .value()
            .replacen(&u32::MAX.to_string(), "4294967296", 1),
        ];
        let exe = std::env::current_exe().map_err(|_| Failed)?;
        let job = job(&Hooks::NONE).map_err(|_| Failed)?;
        let mut all = true;
        for (case, text) in cases.iter().enumerate() {
            let mut line = OsString::from("\"");
            line.push(exe.as_os_str());
            line.push(format!(
                "\" --role=windows-child-silent {TOKEN_ARGUMENT}{text}"
            ));
            let child = sys::start_in_job(exe.as_os_str(), &line, &job).map_err(|_| Failed)?;
            let watch = ProcessWatch::new(child);
            let code = if watch.wait(LONG) {
                sys::exit_code(watch.process())
            } else {
                watch.terminate();
                None
            };
            if code != Some(u32::from(EXIT_REFUSED)) {
                all = false;
                say(out, &case_line(case, code));
            }
        }
        if all {
            say(out, ALL_TOKENS_REFUSED);
        }
        drop((section, frame, to_child, to_host, mutex));
        Ok(())
    })();
    ended(out, outcome)
}

/// Starts this helper suspended inside the job, terminates it through its
/// watch and says how it ended.
pub fn host_terminate_suspended(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let exe = std::env::current_exe().map_err(|_| Failed)?;
        let job = job(&Hooks::NONE).map_err(|_| Failed)?;
        let mut line = OsString::from("\"");
        line.push(exe.as_os_str());
        line.push("\" --role=windows-child-silent");
        let child =
            sys::start_suspended_in_job(exe.as_os_str(), &line, &job).map_err(|_| Failed)?;
        let watch = ProcessWatch::new(child);
        watch.terminate();
        say_end(out, &watch, watch.process());
        Ok(())
    })();
    ended(out, outcome)
}

/// Starts a child that parks without reading its channel, terminates it
/// through its watch and says how it ended.
pub fn host_terminate_ignoring(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let started = started_ready(out, "windows-child-park")?;
        started.child.terminate();
        say_end(out, &*started.child, started.receiver.peer().process());
        Ok(())
    })();
    ended(out, outcome)
}

/// Starts a child that parks, opens it once more by its id with the right
/// to terminate, drops every part of the start (the watch, the sender, the
/// receiver, the wake), then terminates the child itself with
/// [`DROPPED_WATCH_EXIT`] and says how it ended: the first terminate fixes
/// a process's exit code, so that code means the drop had not ended it
/// (a host's terminate gives 5, the child's own exits 1 to 4).
pub fn host_dropped_watch(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let started = started_ready(out, "windows-child-park")?;
        let pid = sys::process_id(started.receiver.peer().process());
        let again = sys::open_process(pid, sys::WATCH_QUERY_AND_TERMINATE).map_err(|_| Failed)?;
        drop(started);
        sys::terminate(&again, DROPPED_WATCH_EXIT);
        let watch = ProcessWatch::new(again);
        say_end(out, &watch, watch.process());
        Ok(())
    })();
    ended(out, outcome)
}

/// Puts itself into a job with a UI limit, starts a child and says whether
/// the child is in this host's own job.
pub fn host_outer_ui_job(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let _outer = sys::enter_a_ui_limited_job().map_err(|_| Failed)?;
        let started = started_ready(out, "windows-child-park")?;
        let job = job(&Hooks::NONE).map_err(|_| Failed)?;
        let inside = sys::in_job(started.receiver.peer().process(), &job).unwrap_or(false);
        say(out, if inside { IN_OUR_JOB } else { NOT_IN_OUR_JOB });
        started.child.terminate();
        Ok(())
    })();
    ended(out, outcome)
}

/// Makes the write end of a pipe inheritable, starts a child that parks
/// (alive for the whole check), drops its own write end, and says whether
/// the read end reaches its end within the bound while the child lives:
/// it does only if the child did not inherit the write end.
pub fn host_nothing_inherited(args: &[String], out: &mut dyn Write) -> ExitCode {
    let _ = args;
    let outcome = (|| {
        let (mut reading, writing) = std::io::pipe().map_err(|_| Failed)?;
        sys::make_inheritable(writing.as_raw_handle()).map_err(|_| Failed)?;
        let started = started_ready(out, "windows-child-park")?;
        drop(writing);
        let (ended_tx, ended_rx) = mpsc::channel();
        let _ = thread::Builder::new().spawn(move || {
            let mut sink = Vec::new();
            let _ = reading.read_to_end(&mut sink);
            let _ = ended_tx.send(());
        });
        let reached = ended_rx.recv_timeout(LONG).is_ok();
        let reached = reached && !started.child.has_exited();
        say(out, if reached { PIPE_ENDED } else { PIPE_OPEN });
        started.child.terminate();
        Ok(())
    })();
    ended(out, outcome)
}
