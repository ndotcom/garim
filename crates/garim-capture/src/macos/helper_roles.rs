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

use std::ffi::CString;
use std::io::{BufRead, BufReader, Lines, Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Child, ChildStdin, ChildStdout, Command, ExitCode, Stdio};
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::macos::mach::{self, Mapping, MemoryEntry};
use crate::macos::peer::{OwnIdentity, PeerError};
use crate::macos::rendezvous::{
    Endpoint, Patience, REQUEST_ID, RendezvousError, SpawnValue, answer_with_memory, join,
};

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
    let admitted = endpoint.admit(&own, &value, &memory, one_request());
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
