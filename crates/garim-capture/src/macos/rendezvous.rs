// SPDX-License-Identifier: GPL-3.0-or-later
//! How a host and the capture child it started find each other, prove to
//! each other that they are this build, and hand over the frame memory.
//!
//! 1. The host checks in a name nobody can guess: a prefix and 128 fresh
//!    random bits, no process id (as Firefox and Crashpad make theirs; a
//!    guessable name could be checked in first by another process).
//! 2. The child looks the name up and sends one request: the spawn value
//!    (16 random bytes it read from the pipe its starter handed it, never
//!    from the command line) and a send-once reply right of its own.
//! 3. The host accepts as THE request only a message with the request's
//!    id, exactly the spawn value, a reply right, no port, and a sender
//!    [`OwnIdentity::admits`]. Anything else is dropped with its rights,
//!    never answered, and counts against the patience; the wait goes on,
//!    so a stranger cannot end the real child's meeting, only spend it. On
//!    THE request the host answers with the memory entry and its length,
//!    and the endpoint is gone: one request is accepted, ever.
//! 4. The child takes the answer only if it has the answer's id, one port,
//!    a sane length, and a sender this build admits. A host that drops the
//!    request (or dies) makes the kernel tell the reply port at once that
//!    the send-once right is gone: the child ends `NotAdmitted`.
//!
//! The binding to one spawn is the value over the inherited pipe (Crashpad's
//! shared secret); the identity is the audit token (no process id decides
//! anything). Neither half retries; every bound is a count of receives and
//! the kernel's per-call timeout, so no clock is read: the host's meeting
//! also ends when the question its caller hands it, asked before every
//! receive, says no. Nothing is logged.

use std::ffi::{CStr, CString};
use std::time::Duration;

use crate::macos::mach::{
    self, MachError, MemoryEntry, NOTIFY_SEND_ONCE, ReceiveRight, Received, ReplyRight,
};
use crate::macos::peer::{self, OwnIdentity, PeerError};

/// The request's message id: "GR", protocol version 1, kind 1.
pub(crate) const REQUEST_ID: i32 = 0x4752_0011;
/// The answer's message id: "GR", protocol version 1, kind 2.
pub(crate) const ANSWER_ID: i32 = 0x4752_0012;
/// Every endpoint's name begins with this, then `.` and 32 hex digits.
pub(crate) const NAME_PREFIX: &str = "me.netwalk.garim.capture";
/// The largest memory entry a child accepts from a host: it bounds how
/// much memory a host can make its child map. The capture mode's frame
/// ring must fit under it (several 4K BGRA frames do, by far).
pub(crate) const ENTRY_CEILING: usize = 256 << 20;

/// A meeting failed: what the caller needs to say why, numbers only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RendezvousError {
    /// The system gave no random bytes.
    #[error("no randomness")]
    Entropy,
    /// The host's question said no before a receive.
    #[error("given up")]
    GivenUp,
    /// A Mach call failed.
    #[error(transparent)]
    Mach(MachError),
    /// The patience was spent with no acceptable request.
    #[error("nobody came")]
    NobodyCame,
    /// The host dropped the request: the kernel's notice came, no answer.
    #[error("not admitted")]
    NotAdmitted,
    /// The other side is not this build, or no longer running.
    #[error(transparent)]
    Refused(PeerError),
    /// An answer of the wrong id, without its port, or with a bad length.
    #[error("unexpected answer")]
    Unexpected,
}

/// The endpoint name made of `random`: [`NAME_PREFIX`], a dot and the 32
/// lower-case hex digits of the 16 bytes.
pub(crate) fn endpoint_name_of(random: &[u8; 16]) -> String {
    format!("{NAME_PREFIX}.{}", peer::hex(random))
}

/// Whether `text` has exactly the form [`endpoint_name_of`] makes:
/// [`NAME_PREFIX`], a dot and exactly 32 of `0-9a-f`.
pub(crate) fn is_endpoint_name(text: &str) -> bool {
    text.strip_prefix(NAME_PREFIX)
        .and_then(|rest| rest.strip_prefix('.'))
        .is_some_and(|digits| {
            digits.len() == 32
                && digits
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
}

/// How long a half waits: at most `messages` receives of at most `each`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Patience {
    pub(crate) each: Duration,
    pub(crate) messages: u32,
}

/// The secret binding one child to its spawn. Never logged; no `Debug`.
pub(crate) struct SpawnValue([u8; 16]);

impl SpawnValue {
    pub(crate) fn fresh() -> Result<SpawnValue, RendezvousError> {
        mach::random_bytes()
            .map(SpawnValue)
            .ok_or(RendezvousError::Entropy)
    }

    pub(crate) fn from_bytes(bytes: [u8; 16]) -> SpawnValue {
        SpawnValue(bytes)
    }

    pub(crate) fn bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

/// The host's checked-in name, before the one request it accepts.
pub(crate) struct Endpoint {
    port: ReceiveRight,
    name: CString,
}

impl Endpoint {
    /// Checks a fresh name in. Fails when the system gives no randomness
    /// or the bootstrap server refuses the name.
    pub(crate) fn open() -> Result<Endpoint, RendezvousError> {
        let random = mach::random_bytes().ok_or(RendezvousError::Entropy)?;
        let name =
            CString::new(endpoint_name_of(&random)).map_err(|_| RendezvousError::Unexpected)?;
        let port = mach::check_in(&name).map_err(RendezvousError::Mach)?;
        Ok(Endpoint { port, name })
    }

    /// The name, for the child's argument.
    pub(crate) fn name(&self) -> &CStr {
        &self.name
    }

    /// Waits for THE child's request and answers it with `memory`, asking
    /// `go_on` before every receive: on a no it returns
    /// [`RendezvousError::GivenUp`] without receiving again. The endpoint
    /// is consumed: its name is gone whatever the outcome.
    pub(crate) fn admit(
        self,
        own: &OwnIdentity,
        value: &SpawnValue,
        memory: &MemoryEntry,
        patience: Patience,
        go_on: &dyn Fn() -> bool,
    ) -> Result<(), RendezvousError> {
        for _ in 0..patience.messages {
            if !go_on() {
                return Err(RendezvousError::GivenUp);
            }
            let received = match mach::receive(&self.port, patience.each) {
                Ok(received) => received,
                Err(MachError::TooLarge | MachError::TimedOut) => continue,
                Err(error) => return Err(RendezvousError::Mach(error)),
            };
            if let Some(reply) = the_request(received, own, value) {
                return answer_with_memory(reply, memory).map_err(RendezvousError::Mach);
            }
        }
        Err(RendezvousError::NobodyCame)
    }

    /// One message, unchecked: for the test helper's roles that show what
    /// a host without the checks would do, and for the tests.
    #[cfg(any(test, feature = "helper"))]
    pub(crate) fn receive_unchecked(&self, wait: Duration) -> Result<Received, MachError> {
        mach::receive(&self.port, wait)
    }
}

/// The reply right of `received` if it is THE request; otherwise it is
/// dropped here with every right it carried, unanswered.
fn the_request(received: Received, own: &OwnIdentity, value: &SpawnValue) -> Option<ReplyRight> {
    let shaped = received.id == REQUEST_ID
        && received.body.as_slice() == value.bytes()
        && received.entry.is_none();
    if !shaped || own.admits(&received.sender).is_err() {
        return None;
    }
    received.reply
}

/// The answer to an accepted request: the entry and its length.
pub(crate) fn answer_with_memory(reply: ReplyRight, memory: &MemoryEntry) -> Result<(), MachError> {
    let length = (memory.len() as u64).to_le_bytes();
    mach::answer(reply, ANSWER_ID, &length, memory)
}

/// The child's half: looks `name` up, asks with `value`, and takes the
/// memory only from an answer of this build. Blocks at most two `each`.
pub(crate) fn join(
    name: &CStr,
    value: &SpawnValue,
    own: &OwnIdentity,
    patience: Patience,
) -> Result<MemoryEntry, RendezvousError> {
    let endpoint = mach::look_up(name).map_err(RendezvousError::Mach)?;
    let reply = mach::reply_port().map_err(RendezvousError::Mach)?;
    mach::send(
        &endpoint,
        REQUEST_ID,
        value.bytes(),
        Some(&reply),
        patience.each,
    )
    .map_err(RendezvousError::Mach)?;
    let answer = mach::receive(&reply, patience.each).map_err(RendezvousError::Mach)?;
    take_answer(answer, own)
}

/// Everything is checked before the port becomes a [`MemoryEntry`]; a
/// refused answer's port is dropped unmapped.
fn take_answer(answer: Received, own: &OwnIdentity) -> Result<MemoryEntry, RendezvousError> {
    if answer.id == NOTIFY_SEND_ONCE {
        return Err(RendezvousError::NotAdmitted);
    }
    if answer.id != ANSWER_ID {
        return Err(RendezvousError::Unexpected);
    }
    own.admits(&answer.sender)
        .map_err(RendezvousError::Refused)?;
    let len = stated_length(answer.body.as_slice()).ok_or(RendezvousError::Unexpected)?;
    let port = answer.entry.ok_or(RendezvousError::Unexpected)?;
    Ok(MemoryEntry::from_received(port, len))
}

/// A length of whole pages, not zero, at most [`ENTRY_CEILING`].
fn stated_length(body: &[u8]) -> Option<usize> {
    let bytes: [u8; 8] = body.try_into().ok()?;
    let len = usize::try_from(u64::from_le_bytes(bytes)).ok()?;
    let sane = len != 0 && len % mach::page_size() == 0 && len <= ENTRY_CEILING;
    sane.then_some(len)
}
