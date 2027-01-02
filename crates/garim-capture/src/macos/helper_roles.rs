// SPDX-License-Identifier: GPL-3.0-or-later
//! This system's roles of the test helper binary `capture-helper`, for the
//! integration tests that need a second process or a second build. Never
//! packaged; compiled only with the test-only feature `helper`.
//!
//! Each role writes fixed lines (and, for `identity`, the hex of a code
//! hash): never a name, a path or a value. Every child a role starts is
//! killed and reaped if the role fails; a host role waits for its child's
//! exit before it returns, so the child's outcome is its own and not the
//! effect of its host vanishing. Every receive has one long, finite wait.

use std::cell::RefCell;
use std::ffi::{CStr, CString, OsStr};
use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::num::{NonZeroU8, NonZeroU32};
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use garim_core::{CaptureErrorKind, CaptureTime, FrameSize, Stage, StageError};

use crate::capture::{
    Access, Capture, CaptureRequest, Device, DeviceFormat, DeviceId, END_ASK_BOUND,
    END_FINAL_BOUND, EndState, Ends, Haste, How, OnArrival, Reopener, WhenGone,
};
use crate::capture_process::{self, Hardening};
use crate::convert::{ColourRange, Plane, SourcePicture, SourcePlanes};
use crate::handoff::{self, FrameReceiver, Publisher, TimeoutHook};
use crate::macos::backend::{self, MacBackend, PolicyMaker, START_PATIENCE};
use crate::macos::enter::{self, CAMERA_THREAD};
use crate::macos::hardened;
use crate::macos::mach::{self, Mapping, MemoryEntry};
use crate::macos::peer::{OwnIdentity, PeerError};
use crate::macos::pipe;
use crate::macos::rendezvous::{
    Endpoint, NAME_PREFIX, Patience, REQUEST_ID, RendezvousError, SpawnValue, answer_with_memory,
    join,
};
use crate::macos::responsible;
use crate::macos::spawn::{self, ChildProcess, SpawnPlan};
use crate::process::child::{EXIT_CHANNEL_ENDED, EXIT_REFUSED, StateSink};
use crate::process::fake::{FakeBackend, FakeClock, FakeSystem};
use crate::process::host::ProcessCapture;
use crate::process::reader::ask_to_open;
use crate::process::records::ChildState;
use crate::process::ring::init;
use crate::process::seams::{Backend, Exited, PeerGone, Put, Receiver, Sender, Wake};

/// The host admitted its child.
pub const HOST_ADMITTED: &str = "host: admitted";
/// The host's patience was spent with no acceptable request.
pub const HOST_NOBODY_CAME: &str = "host: nobody came";
/// The host's meeting failed otherwise.
pub const HOST_FAILED: &str = "host: failed";
/// The host found the child's pattern in the shared memory.
pub const PATTERN_SEEN: &str = "host: the child's pattern is in the memory";
/// The host did not find the child's pattern in the shared memory.
pub const PATTERN_MISSING: &str = "host: the child's pattern is not in the memory";
/// The child joined and was given memory.
pub const CHILD_JOINED: &str = "child: joined";
/// The child wrote its pattern through the memory.
pub const CHILD_WRITTEN: &str = "child: written";
/// The child's check refused the answering host's code.
pub const CHILD_REFUSED: &str = "child: refused by the check";
/// No running code had the answering host's token.
pub const CHILD_NO_SUCH_PEER: &str = "child: no such peer";
/// The host dropped the child's request (the kernel's notice came).
pub const CHILD_NOT_ADMITTED: &str = "child: not admitted";
/// The answer had the wrong id, no port or a bad length.
pub const CHILD_UNEXPECTED: &str = "child: unexpected answer";
/// The child's meeting failed otherwise.
pub const CHILD_FAILED: &str = "child: failed";
/// The child's meeting returned an error: nothing was mapped.
pub const CHILD_MAPPED_NOTHING: &str = "child: mapped nothing";
/// The idle role runs (in the place of the sender that replaced itself).
pub const IDLE_RUNS: &str = "idle: runs";
/// The held token of the swapped sender names no running code.
pub const CHECKER_NO_SUCH_PEER: &str = "checker: no such peer";
/// The held token's code was refused.
pub const CHECKER_REFUSED: &str = "checker: refused";
/// The held token's code was admitted.
pub const CHECKER_ADMITTED: &str = "checker: admitted";
/// The sender's process did not report the idle role: nothing was checked.
pub const CHECKER_NO_SWAP: &str = "checker: the sender did not swap";
/// The unchecked host answered a request with memory.
pub const UNCHECKED_ANSWERED: &str = "unchecked: answered";
/// The unchecked host got no request with a reply right.
pub const UNCHECKED_NO_REQUEST: &str = "unchecked: no request";
/// Begins the identity role's line; the code hash in hex follows.
pub const IDENTITY_PREFIX: &str = "identity: ";
/// A role could not be carried out (bad arguments, a failed start).
pub const ROLE_FAILED: &str = "role: failed";

/// One long, finite wait per receive.
const LONG: Duration = Duration::from_secs(30);
const PATTERN: u64 = 0x9E37_79B9_7F4A_7C15;

/// Any failure of a role's own steps; the role says [`ROLE_FAILED`].
struct Failed;

impl<E: std::error::Error> From<E> for Failed {
    fn from(_: E) -> Failed {
        Failed
    }
}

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

fn arg(args: &[String], at: usize) -> Result<&str, Failed> {
    args.get(at).map(String::as_str).ok_or(Failed)
}

fn one_request() -> Patience {
    Patience {
        each: LONG,
        messages: 1,
    }
}

/// A child started in a role, with the spawn value on its standard input;
/// killed and reaped when dropped.
struct Started {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Lines<BufReader<ChildStdout>>,
}

impl Started {
    fn new(exe: &str, role: &str, args: &[&str], value: &SpawnValue) -> Result<Started, Failed> {
        let mut child = Command::new(exe)
            .arg(format!("--role={role}"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let stdout = child.stdout.take().ok_or(Failed)?;
        let mut started = Started {
            stdin: child.stdin.take(),
            child,
            lines: BufReader::new(stdout).lines(),
        };
        started
            .stdin
            .as_mut()
            .ok_or(Failed)?
            .write_all(value.bytes())?;
        Ok(started)
    }

    /// Closes the child's input, passes on its remaining lines and waits
    /// for its exit.
    fn finish(mut self, out: &mut dyn Write) -> Result<(), Failed> {
        self.stdin = None;
        for line in self.lines.by_ref() {
            say(out, &line?);
        }
        self.child.wait()?;
        Ok(())
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `macos-meet-host <child executable>`: opens an endpoint, starts the
/// executable as `macos-meet-child`, admits, and once admitted checks the
/// child's pattern through its own mapping.
pub fn meet_host(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = host_meeting(args, out);
    ended(out, outcome)
}

fn host_meeting(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let own = OwnIdentity::of_this_process()?;
    let endpoint = Endpoint::open()?;
    let value = SpawnValue::fresh()?;
    let memory = MemoryEntry::new(1)?;
    let name = endpoint.name().to_str()?.to_owned();
    let mut child = Started::new(arg(args, 0)?, "macos-meet-child", &[&name], &value)?;
    let admitted = endpoint.admit(&own, &value, &memory, one_request(), &|| true);
    say(out, host_line(admitted));
    let mapping = admitted.ok().map(|()| memory.map()).transpose()?;
    child.stdin = None;
    for line in child.lines.by_ref() {
        let line = line?;
        say(out, &line);
        if let (CHILD_WRITTEN, Some(mapping)) = (line.as_str(), &mapping) {
            say(
                out,
                if holds_pattern(mapping) {
                    PATTERN_SEEN
                } else {
                    PATTERN_MISSING
                },
            );
        }
    }
    child.finish(out)
}

fn host_line(admitted: Result<(), RendezvousError>) -> &'static str {
    match admitted {
        Ok(()) => HOST_ADMITTED,
        Err(RendezvousError::NobodyCame) => HOST_NOBODY_CAME,
        Err(_) => HOST_FAILED,
    }
}

fn holds_pattern(mapping: &Mapping) -> bool {
    let words = mapping.words();
    words
        .iter()
        .enumerate()
        .all(|(i, word)| word.load(Ordering::Relaxed) == PATTERN ^ i as u64)
}

/// `macos-meet-child <name>`: reads exactly the 16 bytes of the value
/// (its host keeps the pipe open while it admits), joins, and writes a
/// pattern through the memory; or says what kind of refusal ended it.
pub fn meet_child(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = child_meeting(args, out);
    ended(out, outcome)
}

fn child_meeting(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let name = CString::new(arg(args, 0)?)?;
    let value = read_value()?;
    let own = OwnIdentity::of_this_process()?;
    match join(&name, &value, &own, one_request()) {
        Ok(entry) => {
            say(out, CHILD_JOINED);
            let mapping = entry.map()?;
            for (i, word) in mapping.words().iter().enumerate() {
                word.store(PATTERN ^ i as u64, Ordering::Relaxed);
            }
            say(out, CHILD_WRITTEN);
        }
        Err(error) => {
            say(out, child_line(error));
            say(out, CHILD_MAPPED_NOTHING);
        }
    }
    Ok(())
}

fn child_line(error: RendezvousError) -> &'static str {
    match error {
        RendezvousError::Refused(PeerError::NoSuchPeer(_)) => CHILD_NO_SUCH_PEER,
        RendezvousError::Refused(PeerError::Refused(_)) => CHILD_REFUSED,
        RendezvousError::NotAdmitted => CHILD_NOT_ADMITTED,
        RendezvousError::Unexpected => CHILD_UNEXPECTED,
        _ => CHILD_FAILED,
    }
}

fn read_value() -> Result<SpawnValue, Failed> {
    let mut bytes = [0; 16];
    std::io::stdin().lock().read_exact(&mut bytes)?;
    Ok(SpawnValue::from_bytes(bytes))
}

/// `macos-swap-sender <executable> <name>`: sends one request with the
/// value it reads, then replaces itself by `exec` with the executable in
/// the role `macos-idle`, keeping its process and its pipes.
pub fn swap_sender(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = send_and_swap(args);
    ended(out, outcome)
}

fn send_and_swap(args: &[String]) -> Result<(), Failed> {
    let idle = arg(args, 0)?;
    let name = CString::new(arg(args, 1)?)?;
    let value = read_value()?;
    let endpoint = mach::look_up(&name)?;
    let reply = mach::reply_port()?;
    mach::send(&endpoint, REQUEST_ID, value.bytes(), Some(&reply), LONG)?;
    // Returns only when the exec failed.
    Err(Command::new(idle).arg("--role=macos-idle").exec().into())
}

/// `macos-idle`: says it runs, then waits for its input to close.
pub fn idle(_args: &[String], out: &mut dyn Write) -> ExitCode {
    say(out, IDLE_RUNS);
    let outcome = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink())
        .map(|_| ())
        .map_err(Failed::from);
    ended(out, outcome)
}

/// `macos-swap-checker <sender executable> <idle executable>`: starts the
/// sender, receives its request and holds it unchecked, and only after the
/// sender's process reported the idle role checks the held token.
pub fn swap_checker(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = check_after_swap(args, out);
    ended(out, outcome)
}

fn check_after_swap(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let own = OwnIdentity::of_this_process()?;
    let endpoint = Endpoint::open()?;
    let value = SpawnValue::fresh()?;
    let name = endpoint.name().to_str()?.to_owned();
    let idle = arg(args, 1)?;
    let mut sender = Started::new(arg(args, 0)?, "macos-swap-sender", &[idle, &name], &value)?;
    let request = endpoint.receive_unchecked(LONG)?;
    let swapped = matches!(sender.lines.next(), Some(Ok(line)) if line == IDLE_RUNS);
    let line = if !swapped {
        CHECKER_NO_SWAP
    } else {
        match own.admits(&request.sender) {
            Ok(()) => CHECKER_ADMITTED,
            Err(PeerError::NoSuchPeer(_)) => CHECKER_NO_SUCH_PEER,
            Err(_) => CHECKER_REFUSED,
        }
    };
    say(out, line);
    sender.finish(out)
}

/// `macos-answer-unchecked <child executable>`: starts the executable as
/// `macos-meet-child` and answers its one request with fresh memory
/// WITHOUT checking the sender, through the same answer `admit` sends: a
/// host willing to hand memory to anyone.
pub fn answer_unchecked(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = answer_without_check(args, out);
    ended(out, outcome)
}

fn answer_without_check(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let endpoint = Endpoint::open()?;
    let value = SpawnValue::fresh()?;
    let memory = MemoryEntry::new(1)?;
    let name = endpoint.name().to_str()?.to_owned();
    let child = Started::new(arg(args, 0)?, "macos-meet-child", &[&name], &value)?;
    let request = endpoint.receive_unchecked(LONG)?;
    match request.reply {
        Some(reply) => {
            answer_with_memory(reply, &memory)?;
            say(out, UNCHECKED_ANSWERED);
        }
        None => say(out, UNCHECKED_NO_REQUEST),
    }
    child.finish(out)
}

/// `macos-identity`: the hex of this build's code hash.
pub fn identity(_args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = OwnIdentity::of_this_process()
        .map(|own| say(out, &format!("{IDENTITY_PREFIX}{}", own.code_hash_hex())))
        .map_err(Failed::from);
    ended(out, outcome)
}

// The capture child's life (two processes over the real backend, with a
// fake camera in the child): roles of the slice that fills the process
// seams for macOS.

/// The host's open returned.
pub const OPENED: &str = "host: opened";
/// The host's open failed at the ready bound.
pub const OPEN_TIMED_OUT: &str = "host: the open timed out";
/// The host's open could start or meet no child.
pub const OPEN_NOT_STARTED: &str = "host: no child was started";
/// The host's open failed otherwise.
pub const OPEN_FAILED: &str = "host: the open failed otherwise";
/// Every frame the host took was the fake's picture, the last at the
/// last picture's capture time.
pub const FRAMES_CROSSED: &str = "host: the frames crossed whole and in time";
/// A frame the host took was not the fake's picture, or none came.
pub const FRAMES_WRONG: &str = "host: the frames did not cross";
/// The first thing the host's receiver gave that was not a timeout was
/// `Busy`: the child's report of an interruption crossed and the host's
/// reader published it.
pub const INTERRUPTED_BUSY: &str = "host: the interruption is busy in the mailbox";
/// A frame, another error, or nothing at all came in the place of `Busy`.
pub const INTERRUPTION_WRONG: &str = "host: the interruption did not cross";
/// The backend's start alone returned a child.
pub const STARTED: &str = "host: started";
/// An ending's state: under way.
pub const END_ENDING: &str = "end: ending";
/// An ending's state: ended, the child exited when asked.
pub const END_BY_ITSELF: &str = "end: ended by itself";
/// An ending's state: ended, a child was terminated.
pub const END_TERMINATED: &str = "end: ended, terminated";
/// An ending's state: not ended within the final bound.
pub const END_NOT_ENDED: &str = "end: not ended";
/// Begins the line with the child's pid.
pub const PID_PREFIX: &str = "pid: ";
/// The child exited with 1.
pub const STATUS_EXITED_1: &str = "status: exited 1";
/// The child exited with 2.
pub const STATUS_EXITED_2: &str = "status: exited 2";
/// The child exited with 3.
pub const STATUS_EXITED_3: &str = "status: exited 3";
/// The child exited with 9: its role broke before the entry.
pub const STATUS_EXITED_9: &str = "status: exited 9";
/// The child was killed by SIGKILL.
pub const STATUS_KILLED: &str = "status: killed";
/// The child ended in another way.
pub const STATUS_OTHER: &str = "status: other";
/// No status of the child was seen.
pub const STATUS_UNKNOWN: &str = "status: unknown";
/// The host's backend started the child, met it and sent its request to
/// open, through the neutral sending of the request.
pub const ASKED: &str = "host: started and asked";
/// The child had already exited when the host role looked.
pub const CHILD_ALREADY_GONE: &str = "host: the child had already exited";
/// Begins the line with what a relayed child wrote to its pipe.
pub const RELAY_PREFIX: &str = "relay: ";
/// A second take of the inherited ends was refused.
pub const SECOND_TAKE_REFUSED: &str = "the second take was refused";
/// A second take of the inherited ends was given.
pub const SECOND_TAKE_GIVEN: &str = "the second take was given";
/// Begins the line with the descriptors the child found open.
pub const FDS_PREFIX: &str = "fds:";
/// The child exited leaving the 16 bytes unread in its pipe.
pub const VALUE_UNREAD: &str = "bare: the 16 bytes are still in the pipe";
/// The pipe did not hold the 16 bytes after the child's exit.
pub const VALUE_TAKEN: &str = "bare: the pipe does not hold the 16 bytes";
/// The child's reading end was still blocking after its exit: it never
/// took its inherited ends.
pub const READ_END_BLOCKING: &str = "bare: the child's reading end is still blocking";
/// The child's reading end was made non-blocking: it took its ends.
pub const READ_END_NOT_BLOCKING: &str = "bare: the child's reading end is not blocking";
/// The system holds the child responsible for itself: it was disclaimed.
pub const RESPONSIBLE_ITSELF: &str = "responsible: itself";
/// The system holds another process responsible for the child.
pub const RESPONSIBLE_ANOTHER: &str = "responsible: another process";
/// The system's query of the responsible process answered no process.
pub const RESPONSIBLE_FAILED: &str = "responsible: the query failed";
/// No loaded image exports the query of the responsible process.
pub const RESPONSIBLE_MISSING: &str = "responsible: no such call";
/// The exit codes by which `macos-responsible-status` says each of the
/// four lines above: above every code the capture child and this helper
/// use (0 to 4, 9, 64 for an unknown role, and 1 for a role's failure).
const RESPONSIBLE_EXITS: [(u8, &str); 4] = [
    (40, RESPONSIBLE_ITSELF),
    (41, RESPONSIBLE_ANOTHER),
    (42, RESPONSIBLE_FAILED),
    (43, RESPONSIBLE_MISSING),
];

/// The capture child role's own failure before the entry: a code no path
/// of the capture mode uses.
const ROLE_BROKE: u8 = 9;
/// An address the `unhardened` word states: no handler of this process is
/// there, so no signal carries it.
const MADE_UP_HANDLER: usize = 0x1000_2000;

/// The frames' size: a row of eight bytes' multiple, as the ring needs.
const FRAME_WIDTH: u32 = 8;
const FRAME_HEIGHT: u32 = 4;
/// The fake picture's one pixel, B, G, R, A.
const PIXEL: [u8; 4] = [0x11, 0x22, 0x33, 0xFF];
/// The child's pictures' capture times, all below the host clock's start
/// (the host refuses a frame from its future). In the product both
/// processes read the one system clock; two fake clocks are arranged so
/// by hand.
const PICTURE_TIMES: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(3),
];
const HOST_START: Duration = Duration::from_secs(1000);
/// What the host's clock moves on every read under `host:step`, so that
/// the ready bound passes after a few reads.
const LARGE_STEP: Duration = Duration::from_secs(1);
/// At most this many silent waits of [`LONG`] for a frame.
const FRAME_WAITS: usize = 4;

fn frame_size() -> Result<FrameSize, Failed> {
    FrameSize::new(FRAME_WIDTH, FRAME_HEIGHT).map_err(Failed::from)
}

fn request(size: FrameSize) -> CaptureRequest {
    CaptureRequest {
        output_size: size,
        fps: NonZeroU32::MIN,
        consumers: NonZeroU8::MIN,
        when_gone: WhenGone::NotFound,
    }
}

/// A child this role holds; killed and waited for when dropped.
struct Held(ChildProcess);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.terminate();
        self.0.wait(LONG);
    }
}

fn status_line(status: Option<ExitStatus>) -> &'static str {
    match status.map(|s| (s.code(), s.signal())) {
        None => STATUS_UNKNOWN,
        Some((Some(1), _)) => STATUS_EXITED_1,
        Some((Some(2), _)) => STATUS_EXITED_2,
        Some((Some(3), _)) => STATUS_EXITED_3,
        Some((Some(9), _)) => STATUS_EXITED_9,
        Some((_, Some(libc::SIGKILL))) => STATUS_KILLED,
        Some(_) => STATUS_OTHER,
    }
}

fn end_line(state: EndState) -> &'static str {
    match state {
        EndState::Ending => END_ENDING,
        EndState::Ended(How::ByItself) => END_BY_ITSELF,
        EndState::Ended(How::Terminated) => END_TERMINATED,
        EndState::NotEnded => END_NOT_ENDED,
    }
}

fn open_line(error: StageError) -> &'static str {
    match error.stage {
        Stage::Capture(CaptureErrorKind::Timeout) => OPEN_TIMED_OUT,
        Stage::Capture(CaptureErrorKind::ProcessNotStarted) => OPEN_NOT_STARTED,
        _ => OPEN_FAILED,
    }
}

/// Waits for this process's standard input to close.
fn wait_input_closed() -> Result<(), Failed> {
    std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink())?;
    Ok(())
}

/// Whether the process `pid`, any process, is gone (dead or dying) within
/// `bound`: for the tests, which watch a child their host left behind.
/// Signals and reaps nothing.
pub fn wait_gone(pid: i32, bound: Duration) -> bool {
    spawn::wait_gone(pid, bound)
}

/// Whether the process `pid` exists now, without waiting: for the tests,
/// before they kill a child's host. It cannot tell a running child from
/// one that exited and is not yet reaped (a zombie counts as there).
pub fn still_there(pid: i32) -> bool {
    spawn::still_there(pid)
}

/// `macos-capture-child [word…] <name>`: the capture child over a fake
/// camera, which delivers three pictures once it is open, entered through
/// the capture mode's own entry. The helper is not `garim-app` and has no
/// `harden`: the role hardens itself (`hardened::harden_for_a_test`), as
/// Windows' roles put the settings in force themselves. The name comes
/// last, as the backend appends it. Words:
///
/// - `unhardened`: does not harden itself and states a made-up handler
///   with every step done; the entry's read-back refuses it.
/// - `told-unhardened`: hardens itself and states a failed step.
/// - `no-handler-stated`: hardens itself and states no handler.
/// - `joined`: the name is taken ONLY through the capture start's own
///   parser, from one argument of the prefix and the name; when that gives
///   nothing the role ends with [`ROLE_BROKE`].
/// - `gated`: the camera's open never returns.
/// - `panic-early`: the camera thread panics before it serves.
/// - `real`: the real system, through the product's entry.
/// - `interrupted`: no picture is delivered, and the camera's receivers
///   are of the role's own hand-off, whose timeout hook reports
///   `InterruptedBegan` through the child side's state sink the first
///   time it runs and is a plain timeout always: so the report is made on
///   the camera thread, inside the neutral loop's wait, after that thread
///   sent `Opened`. The hook sends one small record into a pipe nobody
///   else writes to then; a failed send ends the child through the sink,
///   as it would anywhere.
/// - `hardened`: none of the above (a word for the starter's clarity).
///
/// The camera is wrapped so that an open off the camera thread fails. One
/// thread exists before the entry takes its ends, `helper-pictures`, which
/// waits on a condition and opens nothing (none under `interrupted`). A
/// failure of the role itself before the entry ends it with
/// [`ROLE_BROKE`]. Ends by `exit_now`, never by returning.
pub fn capture_child(args: &[String], _out: &mut dyn Write) -> ExitCode {
    let role = thread::current().id();
    let Some((last, words)) = args.split_last() else {
        spawn::exit_now(ROLE_BROKE)
    };
    let has = |word: &str| words.iter().any(|w| w == word);
    let token = if has("joined") {
        let Some(token) = capture_process::requested(Some(OsStr::new(last)), false) else {
            spawn::exit_now(ROLE_BROKE)
        };
        token
    } else {
        last.as_str()
    };
    let hardening = stated_hardening(&has);
    if has("real") {
        enter::enter_capture_process(token, hardening)
    }
    let system = if has("gated") {
        FakeSystem::new().gated()
    } else {
        FakeSystem::new()
    };
    let interrupted = has("interrupted");
    if !interrupted {
        let delivering = system.clone();
        let delivery = thread::Builder::new()
            .name(String::from("helper-pictures"))
            .spawn(move || deliver_pictures(&delivering));
        if delivery.is_err() {
            spawn::exit_now(ROLE_BROKE)
        }
    }
    let panic_early = has("panic-early");
    let checked = move |states: StateSink| OnCameraThread {
        inner: system,
        role,
        interrupted: interrupted.then_some(states),
        kept: Mutex::new(Vec::new()),
    };
    enter::enter_with(checked, token, hardening, move || {
        if panic_early {
            panic!("the camera thread panics before it serves, as asked");
        }
    })
}

/// What the capture child role states to the entry, after it hardened
/// itself (unless `unhardened`).
fn stated_hardening(has: &dyn Fn(&str) -> bool) -> Hardening {
    if has("unhardened") {
        return Hardening {
            all_done: true,
            fatal_signal_handler: Some(MADE_UP_HANDLER),
        };
    }
    let Some(address) = hardened::harden_for_a_test() else {
        spawn::exit_now(ROLE_BROKE)
    };
    Hardening {
        all_done: !has("told-unhardened"),
        fatal_signal_handler: (!has("no-handler-stated")).then_some(address),
    }
}

/// A capture whose open fails unless it is made on the entry's camera
/// thread: a thread of that name that is not the role's own.
struct OnCameraThread<C: Capture> {
    inner: C,
    role: thread::ThreadId,
    /// Under `interrupted`: the sink the receivers' hook reports to.
    interrupted: Option<StateSink>,
    /// The publishers of the role's own hand-offs, never published to:
    /// kept while the wrapper lives, since a dropped one fails its
    /// receivers.
    kept: Mutex<Vec<Publisher>>,
}

/// Receivers of a hand-off of the role's own for `request`, whose hook
/// reports `InterruptedBegan` to `states` once and is a plain timeout.
fn reporting_hand_off(
    states: &StateSink,
    request: CaptureRequest,
) -> Result<(Publisher, Vec<FrameReceiver>), StageError> {
    let states = states.clone();
    let reported = AtomicBool::new(false);
    let hook: TimeoutHook = Arc::new(move || {
        if !reported.swap(true, Ordering::SeqCst) {
            states.report(ChildState::InterruptedBegan);
        }
        None
    });
    handoff::hand_off(request.output_size, request.consumers, Some(hook))
}

impl<C: Capture> OnCameraThread<C> {
    fn on_the_camera_thread(&self) -> bool {
        let current = thread::current();
        current.name() == Some(CAMERA_THREAD) && current.id() != self.role
    }
}

impl<C: Capture> Capture for OnCameraThread<C> {
    type Camera = C::Camera;

    fn devices(&self) -> Result<Vec<Device>, StageError> {
        self.inner.devices()
    }

    fn formats(&self, device: &DeviceId) -> Result<Vec<DeviceFormat>, StageError> {
        self.inner.formats(device)
    }

    fn default_device(&self) -> Result<Option<DeviceId>, StageError> {
        self.inner.default_device()
    }

    fn open(
        &self,
        device: &DeviceId,
        request: CaptureRequest,
    ) -> Result<(Self::Camera, Vec<FrameReceiver>), StageError> {
        if !self.on_the_camera_thread() {
            return Err(StageError::capture(CaptureErrorKind::Other));
        }
        let (camera, receivers) = self.inner.open(device, request)?;
        let Some(states) = &self.interrupted else {
            return Ok((camera, receivers));
        };
        drop(receivers);
        let (publisher, own) = reporting_hand_off(states, request)?;
        self.kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(publisher);
        Ok((camera, own))
    }

    fn access_status(&self) -> Access {
        self.inner.access_status()
    }

    fn request_access(&self, on_answer: Box<dyn FnOnce(bool) + Send>) -> Access {
        self.inner.request_access(on_answer)
    }

    fn reopener(&self, camera: &Self::Camera) -> Option<Reopener> {
        self.inner.reopener(camera)
    }

    fn on_arrival(&self, notify: OnArrival) {
        self.inner.on_arrival(notify);
    }
}

/// Once the camera is open, its three pictures, in time order.
fn deliver_pictures(system: &FakeSystem) {
    let Ok(size) = frame_size() else {
        return;
    };
    let bytes = PIXEL.repeat((FRAME_WIDTH * FRAME_HEIGHT) as usize);
    let picture = SourcePicture {
        size,
        planes: SourcePlanes::Bgra(Plane {
            bytes: &bytes,
            stride: FRAME_WIDTH as usize * 4,
        }),
        range: ColourRange::Full,
        matrix: None,
    };
    system.wait_opens(1);
    for time in PICTURE_TIMES {
        system.deliver(&picture, CaptureTime::from_duration(time));
    }
}

/// `macos-deaf-child [no-join] <name>`: reads the spawn value, joins
/// (unless `no-join`), and then answers nothing: it takes and drops what
/// its host sends and ends only at the pipe's end.
pub fn deaf_child(args: &[String], out: &mut dyn Write) -> ExitCode {
    let Some((name, modes)) = args.split_last() else {
        return ended(out, Err(Failed));
    };
    let Ok(name) = CString::new(name.as_str()) else {
        return ended(out, Err(Failed));
    };
    let Ok((_sender, mut receiver, mut wake)) = pipe::inherited_for_helper() else {
        spawn::exit_now(EXIT_REFUSED)
    };
    let value = match backend::read_spawn_value(&mut receiver, &mut wake) {
        Ok(value) => value,
        Err(code) => spawn::exit_now(code),
    };
    if !modes.iter().any(|m| m == "no-join")
        && let Ok(own) = OwnIdentity::of_this_process()
    {
        let _ = join(&name, &value, &own, backend::JOIN_PATIENCE);
    }
    let mut bytes = [0; 64];
    loop {
        match receiver.take(&mut bytes) {
            Err(PeerGone) => spawn::exit_now(EXIT_CHANNEL_ENDED),
            Ok(0) => {
                wake.wait(LONG);
            }
            Ok(_) => {}
        }
    }
}

/// What `macos-process-host` was asked.
struct HostArgs {
    exe: CString,
    leading: Vec<CString>,
    /// What the argument with the endpoint's name holds before it.
    prefix: &'static str,
    stop_after_start: bool,
    ask_after_start: bool,
    leave_in_the_meeting: bool,
    hold: bool,
    step: bool,
    impatient: bool,
    gated: bool,
    /// Under `host:interrupted`: waits for `Busy` in place of the
    /// pictures, and prints the child's status after the end.
    interrupted: bool,
}

/// `<child exe> [host:…]… <child role> [child word…]`: the host's own
/// words begin with `host:`; the others are the child's role and words.
fn host_args(args: &[String]) -> Result<HostArgs, Failed> {
    let exe = CString::new(arg(args, 0)?)?;
    let rest = args.get(1..).unwrap_or_default();
    let (host, child): (Vec<&String>, Vec<&String>) =
        rest.iter().partition(|word| word.starts_with("host:"));
    let has = |word: &str| host.iter().any(|w| *w == word);
    let (role, words) = child.split_first().ok_or(Failed)?;
    let joined = has("host:joined");
    let mut leading = vec![CString::new(format!("--role={role}"))?];
    for word in words {
        leading.push(CString::new(word.as_str())?);
    }
    if joined {
        leading.push(CString::new("joined")?);
    }
    Ok(HostArgs {
        exe,
        leading,
        prefix: if joined {
            capture_process::ARGUMENT
        } else {
            ""
        },
        stop_after_start: has("host:stop-after-start"),
        ask_after_start: has("host:ask-after-start"),
        leave_in_the_meeting: has("host:leave-in-the-meeting"),
        hold: has("host:hold"),
        step: has("host:step"),
        impatient: has("host:impatient"),
        interrupted: has("host:interrupted"),
        gated: words.iter().any(|w| *w == "gated"),
    })
}

/// `macos-process-host <child exe> [host:step | host:impatient |
/// host:hold | host:stop-after-start | host:ask-after-start |
/// host:leave-in-the-meeting | host:joined | host:interrupted] <child
/// role> [child word…]`: a
/// `ProcessCapture` over the real backend, on a fake clock that moves 1 ms
/// on every read (and [`LARGE_STEP`] more under `host:step`). By default
/// it opens, takes the frames, ends the camera and prints its ending's
/// state at the end's instant, past the ask bound and past the final
/// bound. `host:hold` opens on a thread and waits for its input to close;
/// `host:stop-after-start` calls the backend's start alone and waits the
/// same; `host:ask-after-start` also sends the request to open.
/// `host:leave-in-the-meeting` calls the backend's start with a question
/// that, at its first ask, prints the child's pid and ends this process.
/// `host:impatient` meets with no patience. `host:joined` passes the
/// endpoint's name as the product does, in one argument after
/// `capture_process::ARGUMENT`, and gives the child the word `joined`.
/// `host:interrupted` (for a child given the word `interrupted`) takes, in
/// place of the frames, the first thing that is not a timeout, which must
/// be `Busy` ([`INTERRUPTED_BUSY`], else [`INTERRUPTION_WRONG`]), and after
/// the three end lines prints the child's status. It prints the child's
/// pid, and where the open failed, the child's status.
pub fn process_host(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = host_process(args, out);
    ended(out, outcome)
}

fn host_process(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let asked = host_args(args)?;
    let clock = FakeClock::new(HOST_START);
    let stepping = clock.clone();
    let step = asked.step;
    clock.tick_on_read(Arc::new(move || {
        if step {
            stepping.advance(LARGE_STEP);
        }
    }));
    let fake = FakeBackend::new(&clock, 16);
    let policy: PolicyMaker =
        Box::new(move |device: &DeviceId, when_gone: WhenGone| fake.policy(device, when_gone));
    let patience = if asked.impatient {
        Patience {
            each: Duration::ZERO,
            messages: 1,
        }
    } else {
        START_PATIENCE
    };
    let backend = MacBackend::new(asked.exe, asked.leading, asked.prefix, policy, patience);
    if asked.leave_in_the_meeting {
        return start_and_leave(&backend, out);
    }
    if asked.stop_after_start || asked.ask_after_start {
        return start_and_hold(&backend, asked.ask_after_start, out);
    }
    let capture = ProcessCapture::new(
        backend,
        FakeSystem::new(),
        clock.as_clock(),
        backend::READY_BOUND,
    );
    if asked.hold {
        return open_and_hold(capture, asked.gated, out);
    }
    open_stream_and_end(capture, asked.interrupted, out)
}

/// The child's pid line, once the backend has spawned it.
fn say_pid(out: &mut dyn Write) -> Result<i32, Failed> {
    let pid = spawn::wait_spawned(0, LONG).ok_or(Failed)?;
    say(out, &format!("{PID_PREFIX}{pid}"));
    Ok(pid)
}

/// The backend's start alone, and with `ask` the request to open sent by
/// the neutral half's own sending; then holds the child until the input
/// closes. With `ask`, the line [`ASKED`] says the child exists, was met
/// and was sent `Start`, the id and `Open`; it does not say the child's
/// camera was entered (no record comes before `Opened`).
fn start_and_hold(backend: &MacBackend, ask: bool, out: &mut dyn Write) -> Result<(), Failed> {
    const START_VALUE: u64 = 1;
    let size = frame_size()?;
    let mut started = backend
        .start(size, &|words| init(words, size, START_VALUE), &|| true)
        .map_err(|_| Failed)?;
    if ask {
        let asking = (size, NonZeroU32::MIN);
        let device = FakeSystem::device();
        if !ask_to_open(&mut started.sender, START_VALUE, &device, asking) {
            return Err(Failed);
        }
    }
    // The role holds the child itself: a non-blocking reap says whether it
    // had already ended by itself, which a look from outside cannot tell
    // from a zombie.
    let line = match (started.child.has_exited(), ask) {
        (true, _) => CHILD_ALREADY_GONE,
        (false, true) => ASKED,
        (false, false) => STARTED,
    };
    say(out, line);
    say_pid(out)?;
    wait_input_closed()?;
    drop(started);
    Ok(())
}

/// The backend's start with a question whose first ask, made after the
/// spawn and before the meeting's first receive, prints the child's pid
/// and ends this process by `exit_now` (0; [`ROLE_BROKE`] when the pid
/// could not be said): the child is left in its meeting with no host. A
/// start that returns without asking fails the role.
fn start_and_leave(backend: &MacBackend, out: &mut dyn Write) -> Result<(), Failed> {
    const START_VALUE: u64 = 1;
    let size = frame_size()?;
    let out = RefCell::new(out);
    let leave = || -> bool {
        match say_pid(&mut **out.borrow_mut()) {
            Ok(_) => spawn::exit_now(0),
            Err(Failed) => spawn::exit_now(ROLE_BROKE),
        }
    };
    let _ = backend.start(size, &|words| init(words, size, START_VALUE), &leave);
    Err(Failed)
}

/// Takes frames until the last picture's; whether each was the fake's
/// picture.
fn take_the_pictures(receiver: &mut FrameReceiver) -> &'static str {
    let last = PICTURE_TIMES.last().map(|t| CaptureTime::from_duration(*t));
    let mut silences = 0;
    while silences < FRAME_WAITS {
        match receiver.next_frame(LONG) {
            Ok(pooled) => {
                let frame = pooled.frame();
                let (bytes, _) = frame.plane();
                if !bytes.as_chunks::<4>().0.iter().all(|pixel| *pixel == PIXEL) {
                    return FRAMES_WRONG;
                }
                if Some(frame.time()) == last {
                    return FRAMES_CROSSED;
                }
            }
            Err(error) if error.stage == Stage::Capture(CaptureErrorKind::Timeout) => {
                silences += 1;
            }
            Err(_) => return FRAMES_WRONG,
        }
    }
    FRAMES_WRONG
}

/// Whether the first thing `receiver` gives that is not a timeout is an
/// error of kind `Busy`; at most [`FRAME_WAITS`] silences are waited out.
fn take_the_interruption(receiver: &mut FrameReceiver) -> &'static str {
    let mut silences = 0;
    while silences < FRAME_WAITS {
        match receiver.next_frame(LONG) {
            Err(error) if error.stage == Stage::Capture(CaptureErrorKind::Timeout) => {
                silences += 1;
            }
            Err(error) if error.stage == Stage::Capture(CaptureErrorKind::Busy) => {
                return INTERRUPTED_BUSY;
            }
            Ok(_) | Err(_) => return INTERRUPTION_WRONG,
        }
    }
    INTERRUPTION_WRONG
}

/// Opens with the reader's turns on a thread of this role, so that the
/// thread's end can be joined before the ending is asked; then waits for
/// the child to be reapable (without reaping it), so that every state
/// printed is decided by what happened, not by timing. With `interrupted`
/// it takes the interruption in place of the pictures and, after the end
/// lines, prints the child's status: an ending that ended has reaped the
/// child (its owner's look at whether it exited is the reap).
fn open_stream_and_end<B: Backend, L: Capture + Send + Sync + 'static>(
    capture: ProcessCapture<B, L>,
    interrupted: bool,
    out: &mut dyn Write,
) -> Result<(), Failed> {
    let size = frame_size()?;
    let opened = capture.open_unstarted(&FakeSystem::device(), request(size));
    let (camera, mut reader, mut receivers) = match opened {
        Ok(opened) => opened,
        Err(error) => {
            say(out, open_line(error));
            // The capture's gate holds the child until it is dropped.
            drop(capture);
            return report_status(out);
        }
    };
    say(out, OPENED);
    let turning = thread::Builder::new()
        .name(String::from("helper-reader"))
        .spawn(move || while reader.turn() {})?;
    let receiver = receivers.first_mut().ok_or(Failed)?;
    let took = if interrupted {
        take_the_interruption(receiver)
    } else {
        take_the_pictures(receiver)
    };
    say(out, took);
    let pid = say_pid(out)?;
    let start = Instant::now();
    let mut ending = Box::new(camera).end(Haste::Ordinary, start);
    turning.join().map_err(|_| Failed)?;
    if !(spawn::wait_gone(pid, LONG) && spawn::wait_waitable(pid)) {
        return Err(Failed);
    }
    for at in [start, start + END_ASK_BOUND, start + END_FINAL_BOUND] {
        say(out, end_line(ending.state(at)));
    }
    if interrupted {
        say(out, status_line(spawn::wait_status_of(pid, LONG)));
    }
    Ok(())
}

/// After a failed open: the child's pid and status once its owner, gone
/// with the capture, has reaped it.
fn report_status(out: &mut dyn Write) -> Result<(), Failed> {
    let pid = say_pid(out)?;
    say(out, status_line(spawn::wait_status_of(pid, LONG)));
    Ok(())
}

fn open_and_hold<L: Capture + Send + Sync + 'static>(
    capture: ProcessCapture<MacBackend, L>,
    gated: bool,
    out: &mut dyn Write,
) -> Result<(), Failed> {
    let size = frame_size()?;
    let (told, lines) = mpsc::channel();
    thread::Builder::new()
        .name(String::from("helper-open"))
        .spawn(move || {
            let line = match capture.open(&FakeSystem::device(), request(size)) {
                Ok((camera, mut receivers)) => {
                    let line = receivers
                        .first_mut()
                        .map_or(FRAMES_WRONG, take_the_pictures);
                    let _ = told.send(line);
                    // Holds the camera, streaming, until the process ends.
                    let _held = (camera, receivers, capture);
                    loop {
                        thread::park();
                    }
                }
                Err(error) => open_line(error),
            };
            let _ = told.send(line);
        })?;
    say_pid(out)?;
    if !gated {
        say(out, lines.recv()?);
    }
    wait_input_closed()
}

/// `macos-fds-host <exe>`: holds a descriptor that is not close-on-exec,
/// spawns `exe` as `macos-fds` and prints the descriptors that child
/// found open.
pub fn fds_host(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = child_descriptors(args, out);
    ended(out, outcome)
}

fn child_descriptors(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let exe = CString::new(arg(args, 0)?)?;
    // Held open across the spawn, inheritable by a plain `exec`.
    let _inheritable = spawn::inheritable_null()?;
    let text = relayed(&exe, c"--role=macos-fds")?;
    say(out, &format!("{FDS_PREFIX}{text}"));
    Ok(())
}

/// Spawns `exe` with `role` and the two pipes, and returns what the child
/// wrote to its pipe up to its end.
fn relayed(exe: &CStr, role: &CStr) -> Result<String, Failed> {
    let (sender, child_read) = pipe::to_child()?;
    let (child_write, mut receiver, mut wake) = pipe::from_child()?;
    let child = Held(spawn::spawn(&SpawnPlan {
        exe,
        args: &[role],
        to_child: child_read.as_raw_fd(),
        from_child: child_write.as_raw_fd(),
    })?);
    drop((child_read, child_write));
    let mut text = Vec::new();
    let mut bytes = [0; 256];
    loop {
        match receiver.take(&mut bytes) {
            Ok(0) => {
                wake.wait(LONG);
            }
            Ok(n) => text.extend_from_slice(bytes.get(..n).unwrap_or_default()),
            Err(PeerGone) => break,
        }
    }
    drop(sender);
    child.0.wait(LONG);
    Ok(String::from_utf8(text)?)
}

/// `macos-relay-host <exe> <role>`: spawns `exe` in `role` with the two
/// pipes and prints what that child wrote to its pipe.
pub fn relay_host(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let exe = CString::new(arg(args, 0)?)?;
        let role = CString::new(format!("--role={}", arg(args, 1)?))?;
        say(out, &format!("{RELAY_PREFIX}{}", relayed(&exe, &role)?));
        Ok(())
    })();
    ended(out, outcome)
}

/// `macos-inherit-twice`: takes its inherited ends, tries again, and
/// writes to its pipe whether the second take was refused.
pub fn inherit_twice(_args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = pipe::inherited_for_helper().map_err(Failed::from).and_then(
        |(mut sender, _receiver, _wake)| {
            let line = if pipe::inherited_for_helper().is_err() {
                SECOND_TAKE_REFUSED
            } else {
                SECOND_TAKE_GIVEN
            };
            (sender.put(line.as_bytes()) == Put::Done)
                .then_some(())
                .ok_or(Failed)
        },
    );
    ended(out, outcome)
}

/// `macos-responsible`: takes its inherited ends and writes to its pipe
/// which process the system holds responsible for it.
pub fn responsible(_args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = pipe::inherited_for_helper().map_err(Failed::from).and_then(
        |(mut sender, _receiver, _wake)| {
            let line = responsible_line();
            (sender.put(line.as_bytes()) == Put::Done)
                .then_some(())
                .ok_or(Failed)
        },
    );
    ended(out, outcome)
}

/// The line for which process the system holds responsible for this one.
fn responsible_line() -> &'static str {
    match responsible::responsible_of_this_process() {
        responsible::Responsible::Itself => RESPONSIBLE_ITSELF,
        responsible::Responsible::Another => RESPONSIBLE_ANOTHER,
        responsible::Responsible::Failed => RESPONSIBLE_FAILED,
        responsible::Responsible::Missing => RESPONSIBLE_MISSING,
    }
}

/// `macos-responsible-status`: takes no ends and exits with the code of
/// [`RESPONSIBLE_EXITS`] for which process the system holds responsible
/// for it.
pub fn responsible_status(_args: &[String], _out: &mut dyn Write) -> ExitCode {
    let line = responsible_line();
    let code = RESPONSIBLE_EXITS.iter().find(|(_, l)| *l == line);
    code.map_or(ExitCode::FAILURE, |(code, _)| ExitCode::from(*code))
}

/// `macos-bare-responsible <exe>`: spawns `exe` as
/// `macos-responsible-status`, with nothing at descriptors 3 and 4, and
/// prints the line its exit code stands for ([`RESPONSIBLE_EXITS`]), or
/// its status line for any other status.
pub fn bare_responsible(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let exe = CString::new(arg(args, 0)?)?;
        let role = c"--role=macos-responsible-status";
        let child = Held(spawn::spawn_without_ends(&exe, &[role])?);
        if !child.0.wait(LONG) {
            return Err(Failed);
        }
        let status = spawn::wait_status_of(child.0.pid(), LONG);
        let code = status.and_then(|s| s.code());
        let line = RESPONSIBLE_EXITS
            .iter()
            .find(|(exit, _)| code == Some(i32::from(*exit)))
            .map_or_else(|| status_line(status), |(_, line)| line);
        say(out, line);
        Ok(())
    })();
    ended(out, outcome)
}

/// `macos-bare-spawn <exe>`: spawns `exe` as `macos-capture-child`, with a
/// name nobody checked in and nothing at descriptors 3 and 4, and prints
/// its status.
pub fn bare_spawn(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = (|| {
        let exe = CString::new(arg(args, 0)?)?;
        let name = CString::new(format!("{NAME_PREFIX}.{}", "0".repeat(32)))?;
        let role = c"--role=macos-capture-child";
        let child = Held(spawn::spawn_without_ends(&exe, &[role, &name])?);
        if !child.0.wait(LONG) {
            return Err(Failed);
        }
        say(out, status_line(spawn::wait_status_of(child.0.pid(), LONG)));
        Ok(())
    })();
    ended(out, outcome)
}

/// `macos-fds`: lists the descriptors open in it before it opens anything
/// itself, and writes them to its host's pipe.
pub fn fds(_args: &[String], out: &mut dyn Write) -> ExitCode {
    let open = spawn::open_descriptors();
    let outcome = pipe::inherited_for_helper().map_err(Failed::from).and_then(
        |(mut sender, _receiver, _wake)| {
            let text: String = open.iter().map(|fd| format!(" {fd}")).collect();
            (sender.put(text.as_bytes()) == Put::Done)
                .then_some(())
                .ok_or(Failed)
        },
    );
    ended(out, outcome)
}

/// `macos-bare-start <exe> [host:no-value] [child:<word>…] [name:<text>]`:
/// makes the two pipes and keeps a copy of the child's read end, spawns
/// `exe` as `macos-capture-child` with the words (`unhardened` when none is
/// given) and the name (a well-formed one nobody checked in when none is
/// given), writes the 16 bytes (under `host:no-value` closes the writing
/// end instead), waits for its exit and prints its status, whether the 16
/// bytes are still unread and whether its reading end is still blocking.
/// The prefixes keep a word and a name from being confused.
pub fn bare_start(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = start_bare(args, out);
    ended(out, outcome)
}

/// What `macos-bare-start` was asked after the executable.
struct BareArgs {
    no_value: bool,
    words: Vec<CString>,
    name: CString,
}

fn bare_args(rest: &[String]) -> Result<BareArgs, Failed> {
    let mut asked = BareArgs {
        no_value: false,
        words: Vec::new(),
        name: CString::new(format!("{NAME_PREFIX}.{}", "0".repeat(32)))?,
    };
    for word in rest {
        if word == "host:no-value" {
            asked.no_value = true;
        } else if let Some(child) = word.strip_prefix("child:") {
            asked.words.push(CString::new(child)?);
        } else if let Some(name) = word.strip_prefix("name:") {
            asked.name = CString::new(name)?;
        } else {
            return Err(Failed);
        }
    }
    if asked.words.is_empty() {
        asked.words.push(CString::new("unhardened")?);
    }
    Ok(asked)
}

fn start_bare(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let exe = CString::new(arg(args, 0)?)?;
    let asked = bare_args(args.get(1..).unwrap_or_default())?;
    let (mut sender, child_read) = pipe::to_child()?;
    let kept = child_read.try_clone()?;
    let (child_write, _receiver, _wake) = pipe::from_child()?;
    let mut child_args: Vec<&CStr> = vec![c"--role=macos-capture-child"];
    child_args.extend(asked.words.iter().map(CString::as_c_str));
    child_args.push(&asked.name);
    let child = Held(spawn::spawn(&SpawnPlan {
        exe: &exe,
        args: &child_args,
        to_child: child_read.as_raw_fd(),
        from_child: child_write.as_raw_fd(),
    })?);
    drop((child_read, child_write));
    // Kept open while the child runs, unless the child is to meet the end.
    let _sender = if asked.no_value {
        drop(sender);
        None
    } else if sender.put(&[0x5a; 16]) == Put::Done {
        Some(sender)
    } else {
        return Err(Failed);
    };
    if !child.0.wait(LONG) {
        return Err(Failed);
    }
    say(out, status_line(spawn::wait_status_of(child.0.pid(), LONG)));
    let unread = pipe::bytes_waiting(&kept)? == 16;
    say(out, if unread { VALUE_UNREAD } else { VALUE_TAKEN });
    let flags = pipe::flags_of(kept.as_raw_fd()).ok_or(Failed)?;
    say(
        out,
        if flags.non_blocking {
            READ_END_NOT_BLOCKING
        } else {
            READ_END_BLOCKING
        },
    );
    Ok(())
}

/// `macos-unchecked-start <exe>`: spawns `exe` as `macos-capture-child`
/// with the pipes and answers its request with memory WITHOUT checking
/// the sender, then prints the child's status.
pub fn unchecked_start(args: &[String], out: &mut dyn Write) -> ExitCode {
    let outcome = start_unchecked(args, out);
    ended(out, outcome)
}

fn start_unchecked(args: &[String], out: &mut dyn Write) -> Result<(), Failed> {
    let exe = CString::new(arg(args, 0)?)?;
    let endpoint = Endpoint::open()?;
    let value = SpawnValue::fresh()?;
    let memory = MemoryEntry::new(1)?;
    let (mut sender, child_read) = pipe::to_child()?;
    let (child_write, _receiver, _wake) = pipe::from_child()?;
    let child = Held(spawn::spawn(&SpawnPlan {
        exe: &exe,
        args: &[c"--role=macos-capture-child", endpoint.name()],
        to_child: child_read.as_raw_fd(),
        from_child: child_write.as_raw_fd(),
    })?);
    drop((child_read, child_write));
    if sender.put(value.bytes()) != Put::Done {
        return Err(Failed);
    }
    let request = endpoint.receive_unchecked(LONG)?;
    match request.reply {
        Some(reply) => {
            answer_with_memory(reply, &memory)?;
            say(out, UNCHECKED_ANSWERED);
        }
        None => say(out, UNCHECKED_NO_REQUEST),
    }
    child.0.wait(LONG);
    say(out, status_line(spawn::wait_status_of(child.0.pid(), LONG)));
    Ok(())
}
