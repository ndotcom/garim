// SPDX-License-Identifier: GPL-3.0-or-later
//! The Mach calls by which a host and its capture child meet and share the
//! frame memory, declared by hand (all in libSystem, which every process
//! links; no crate in the lock declares them), each behind an owner that
//! releases what it holds.
//!
//! Messages are of two shapes only: a simple one (an id and at most
//! [`BODY_MAX`] bytes, optionally with a reply right), and a complex one
//! with exactly one port descriptor carrying a send right. [`receive`]
//! accepts nothing else: any other shape or right is handed whole to
//! `mach_msg_destroy`, which releases every right in it whatever its kind
//! (an owner that deallocates would leave a receive right in this process
//! for good), and the caller sees a message of id zero, which no caller
//! accepts. Every receive asks for the audit trailer, whose token
//! identifies the sending process for `peer`.
//!
//! The layout of a message is the SDK's (`mach/message.h`, packed to four
//! bytes): it is written and read here as fixed byte offsets into one
//! buffer, so no packed struct is ever borrowed.
//!
//! Invariants: no function here takes or returns a process id; a right
//! received is owned by exactly one owner or destroyed with its message;
//! nothing read from shared memory is trusted here.

#![cfg_attr(
    not(any(test, feature = "helper")),
    expect(
        dead_code,
        reason = "the host's side, unused until the product's capture starts children (ADR-0032)"
    )
)]

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use libc::{kern_return_t, mach_port_t};

const MACH_PORT_NULL: mach_port_t = 0;
/// `MACH_PORT_DEAD`: a right that died on its way; no right exists.
const MACH_PORT_DEAD: mach_port_t = !0;
const KERN_SUCCESS: kern_return_t = 0;

// `mach/message.h`.
const MACH_SEND_MSG: c_int = 0x1;
const MACH_RCV_MSG: c_int = 0x2;
const MACH_SEND_TIMEOUT: c_int = 0x10;
const MACH_RCV_TIMEOUT: c_int = 0x100;
const MACH_RCV_TRAILER_AUDIT: c_int = 3;
/// `MACH_RCV_TRAILER_TYPE(MACH_MSG_TRAILER_FORMAT_0) |
/// MACH_RCV_TRAILER_ELEMENTS(MACH_RCV_TRAILER_AUDIT)`.
const RCV_AUDIT_TRAILER: c_int = (MACH_RCV_TRAILER_AUDIT & 0xf) << 24;
const MACH_MSGH_BITS_COMPLEX: u32 = 0x8000_0000;
const MACH_MSG_PORT_DESCRIPTOR: u8 = 0;
const MACH_SEND_TIMED_OUT: kern_return_t = 0x1000_0004;
const MACH_RCV_TIMED_OUT: kern_return_t = 0x1000_4003;
const MACH_RCV_TOO_LARGE: kern_return_t = 0x1000_4004;
const MACH_SEND_INVALID_DEST: kern_return_t = 0x1000_0003;
const MACH_SEND_INTERRUPTED: kern_return_t = 0x1000_0007;
const MACH_RCV_HEADER_ERROR: kern_return_t = 0x1000_400b;
const MACH_RCV_BODY_ERROR: kern_return_t = 0x1000_400c;
/// The high bits of a return code that carry extra information about some
/// errors (which space ran short) without changing the error.
const MACH_MSG_MASK: kern_return_t = 0x0000_3e00;

/// Dispositions as a sender names them; a receiver sees the first three as
/// the kinds `MACH_MSG_TYPE_PORT_RECEIVE`, `_PORT_SEND`, `_PORT_SEND_ONCE`.
#[cfg(test)]
pub(crate) const MOVE_RECEIVE: u32 = 16;
const PORT_SEND: u32 = 17;
pub(crate) const MOVE_SEND_ONCE: u32 = 18;
const PORT_SEND_ONCE: u32 = 18;
const COPY_SEND: u32 = 19;
#[cfg(test)]
pub(crate) const MAKE_SEND: u32 = 20;
pub(crate) const MAKE_SEND_ONCE: u32 = 21;

// `mach/port.h`.
const MACH_PORT_RIGHT_RECEIVE: u32 = 1;

/// The kernel's notice that a send-once right to a port was destroyed
/// unused (`mach/notify.h`): how a requester learns its request was dropped.
pub(crate) const NOTIFY_SEND_ONCE: i32 = 0o107;

// `mach/memory_object_types.h`, `mach/vm_prot.h`, `mach/vm_statistics.h`,
// `mach/vm_inherit.h`.
/// "Named" is the kernel's word for an entry that has a port; it is in no
/// namespace and is reachable only by a right to that port.
const MAP_MEM_NAMED_CREATE: c_int = 0x02_0000;
const VM_PROT_READ: c_int = 1;
const VM_PROT_WRITE: c_int = 2;
const VM_FLAGS_ANYWHERE: c_int = 1;
const VM_INHERIT_NONE: u32 = 2;

/// The largest body either message of the protocol carries.
pub(crate) const BODY_MAX: usize = 16;
const HEADER_LEN: usize = 24;
const DESCRIPTOR_LEN: usize = 12;
/// In the one port descriptor (after the header and the count): the name,
/// a pad word, two pad bytes, then the disposition and the type bytes.
const DISPOSITION_AT: usize = HEADER_LEN + 4 + 10;
const DESCRIPTOR_TYPE_AT: usize = HEADER_LEN + 4 + 11;
/// A complex message: header, descriptor count, one port descriptor.
const COMPLEX_BODY_START: usize = HEADER_LEN + 4 + DESCRIPTOR_LEN;
const MESSAGE_MAX: usize = COMPLEX_BODY_START + BODY_MAX;
/// `mach_msg_audit_trailer_t`: type, size, sequence number, the 8-byte
/// security token and the 32-byte audit token.
const AUDIT_TRAILER_LEN: usize = 52;
const AUDIT_TOKEN_OFFSET: usize = 20;
/// Without `MACH_RCV_LARGE`, a message that does not fit is destroyed by
/// the kernel and reported `TooLarge`.
const BUFFER_LEN: usize = MESSAGE_MAX + AUDIT_TRAILER_LEN;

unsafe extern "C" {
    /// The task's own port name, which the SDK's `mach_task_self()` macro
    /// reads.
    static mach_task_self_: mach_port_t;
    static bootstrap_port: mach_port_t;
    fn mach_msg(
        msg: *mut c_void,
        option: c_int,
        send_size: u32,
        rcv_size: u32,
        rcv_name: mach_port_t,
        timeout: u32,
        notify: mach_port_t,
    ) -> kern_return_t;
    fn mach_msg_destroy(msg: *mut c_void);
    fn mach_port_allocate(task: mach_port_t, right: u32, name: *mut mach_port_t) -> kern_return_t;
    fn mach_port_deallocate(task: mach_port_t, name: mach_port_t) -> kern_return_t;
    fn mach_port_mod_refs(
        task: mach_port_t,
        name: mach_port_t,
        right: u32,
        delta: i32,
    ) -> kern_return_t;
    fn bootstrap_check_in(
        bp: mach_port_t,
        service_name: *const c_char,
        sp: *mut mach_port_t,
    ) -> kern_return_t;
    fn bootstrap_look_up(
        bp: mach_port_t,
        service_name: *const c_char,
        sp: *mut mach_port_t,
    ) -> kern_return_t;
    fn mach_make_memory_entry_64(
        target_task: mach_port_t,
        size: *mut u64,
        offset: u64,
        permission: c_int,
        object_handle: *mut mach_port_t,
        parent_entry: mach_port_t,
    ) -> kern_return_t;
    fn mach_vm_map(
        target_task: mach_port_t,
        address: *mut u64,
        size: u64,
        mask: u64,
        flags: c_int,
        object: mach_port_t,
        offset: u64,
        copy: c_int,
        cur_protection: c_int,
        max_protection: c_int,
        inheritance: u32,
    ) -> kern_return_t;
    fn mach_vm_deallocate(target_task: mach_port_t, address: u64, size: u64) -> kern_return_t;
}

/// What a `mach_msg` return code means for the message and its rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Success,
    /// A send or a receive ran out of its timeout.
    TimedOut,
    /// A send failed and the message is the sender's again, its rights
    /// intact (an invalid destination, an interrupted send; a timed-out
    /// send is the third such case).
    HandedBack,
    /// A message too large for the buffer: the kernel destroyed it.
    TooLarge,
    /// A message was received but its header or body could not be copied
    /// out whole: what came is in the buffer, to be destroyed.
    Dropped,
    /// Anything else, with the code as returned.
    Failed(i32),
}

/// Reads `code` with its modifier bits masked off.
pub(crate) fn classify(code: kern_return_t) -> Outcome {
    match code & !MACH_MSG_MASK {
        KERN_SUCCESS => Outcome::Success,
        MACH_SEND_TIMED_OUT | MACH_RCV_TIMED_OUT => Outcome::TimedOut,
        MACH_SEND_INVALID_DEST | MACH_SEND_INTERRUPTED => Outcome::HandedBack,
        MACH_RCV_TOO_LARGE => Outcome::TooLarge,
        MACH_RCV_HEADER_ERROR | MACH_RCV_BODY_ERROR => Outcome::Dropped,
        _ => Outcome::Failed(code),
    }
}

/// A failed Mach call: numbers only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum MachError {
    /// The kernel's or the bootstrap server's return code.
    #[error("mach call failed: {0:#x}")]
    Kernel(i32),
    /// A send or receive with a timeout ran out of it.
    #[error("mach call timed out")]
    TimedOut,
    /// A message larger than this protocol's largest (destroyed by the
    /// kernel when received), a body over [`BODY_MAX`], or a length that
    /// does not fit.
    #[error("mach message or length too large")]
    TooLarge,
}

/// The trailer's `msgh_audit`: which process sent a message, opaque here.
pub(crate) struct AuditToken(pub(crate) [u32; 8]);

/// A receive right; released when dropped.
pub(crate) struct ReceiveRight(mach_port_t);

/// A send right; released when dropped.
pub(crate) struct SendRight(mach_port_t);

/// A send-once right received as a message's reply port. [`answer`]
/// consumes it; dropped unused, the kernel tells its maker
/// ([`NOTIFY_SEND_ONCE`]).
pub(crate) struct ReplyRight(mach_port_t);

/// The body of a received message.
pub(crate) struct Body {
    bytes: [u8; BODY_MAX],
    len: usize,
}

/// One received message of an accepted shape, every right in it owned.
/// A message of any other shape arrives as id zero with no rights.
pub(crate) struct Received {
    pub(crate) id: i32,
    pub(crate) body: Body,
    pub(crate) sender: AuditToken,
    pub(crate) reply: Option<ReplyRight>,
    pub(crate) entry: Option<SendRight>,
}

/// A memory entry: shared, zero-filled pages reachable only through a
/// right to its port.
pub(crate) struct MemoryEntry {
    port: SendRight,
    len: usize,
}

/// A mapping of a memory entry into this process; unmapped when dropped.
pub(crate) struct Mapping {
    addr: usize,
    len: usize,
}

fn task() -> mach_port_t {
    // SAFETY: reads the process's own task port name, set by libSystem
    // before `main`; no other state is touched.
    unsafe { mach_task_self_ }
}

fn checked(code: kern_return_t) -> Result<(), MachError> {
    if code == KERN_SUCCESS {
        Ok(())
    } else {
        Err(MachError::Kernel(code))
    }
}

fn millis(wait: Duration) -> u32 {
    u32::try_from(wait.as_millis()).unwrap_or(u32::MAX)
}

/// A real right, not a null or dead name.
fn names_a_right(name: mach_port_t) -> bool {
    name != MACH_PORT_NULL && name != MACH_PORT_DEAD
}

/// Releases one user reference of the right `name` denotes. The caller
/// must own that reference: a name released twice can by then denote
/// another right of this process.
fn deallocate(name: mach_port_t) {
    counted_release();
    // SAFETY: the call reads no memory of this process; which right it
    // releases is the caller's contract above.
    unsafe { mach_port_deallocate(task(), name) };
}

#[cfg(test)]
thread_local! {
    static RELEASES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts, for the tests, every release this module makes on this thread.
fn counted_release() {
    #[cfg(test)]
    RELEASES.with(|count| count.set(count.get() + 1));
}

/// How many releases (deallocations, receive-right drops, message
/// destroys) this module has made on this thread.
#[cfg(test)]
pub(crate) fn releases_on_this_thread() -> usize {
    RELEASES.with(std::cell::Cell::get)
}

const fn msgh_bits(remote: u32, local: u32) -> u32 {
    remote | (local << 8)
}

impl Drop for ReceiveRight {
    fn drop(&mut self) {
        counted_release();
        // SAFETY: this owner holds one receive right under this name;
        // releasing it destroys the port and queued messages with it.
        unsafe { mach_port_mod_refs(task(), self.0, MACH_PORT_RIGHT_RECEIVE, -1) };
    }
}

impl Drop for SendRight {
    fn drop(&mut self) {
        // This owner holds one user reference to a send right (or to the
        // dead name it became) under this name.
        deallocate(self.0);
    }
}

impl Drop for ReplyRight {
    fn drop(&mut self) {
        // This owner holds the one send-once right (or its dead name)
        // under this name.
        deallocate(self.0);
    }
}

impl ReplyRight {
    /// The name, which the caller must hand to exactly one new owner
    /// (the message that moves it).
    pub(crate) fn into_raw(self) -> mach_port_t {
        let name = self.0;
        std::mem::forget(self);
        name
    }
}

impl Body {
    pub(crate) fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// Checks `name` in with the bootstrap server: the receive right of a
/// service nobody else holds. Fails when the name is taken.
pub(crate) fn check_in(name: &CStr) -> Result<ReceiveRight, MachError> {
    let mut port = MACH_PORT_NULL;
    // SAFETY: `name` is NUL-terminated and outlives the call; `port` is a
    // valid out-pointer; `bootstrap_port` is set by libSystem before `main`.
    checked(unsafe { bootstrap_check_in(bootstrap_port, name.as_ptr(), &mut port) })?;
    Ok(ReceiveRight(port))
}

/// A send right to the service checked in under `name`.
pub(crate) fn look_up(name: &CStr) -> Result<SendRight, MachError> {
    let mut port = MACH_PORT_NULL;
    // SAFETY: as in `check_in`.
    checked(unsafe { bootstrap_look_up(bootstrap_port, name.as_ptr(), &mut port) })?;
    Ok(SendRight(port))
}

/// A fresh port to receive one answer on.
pub(crate) fn reply_port() -> Result<ReceiveRight, MachError> {
    let mut port = MACH_PORT_NULL;
    // SAFETY: `port` is a valid out-pointer; the call creates a new name.
    checked(unsafe { mach_port_allocate(task(), MACH_PORT_RIGHT_RECEIVE, &mut port) })?;
    Ok(ReceiveRight(port))
}

/// A simple message to `to`: `id` and `body` (padded to whole words with
/// zeros); `reply` becomes a send-once right the receiver may answer on.
/// Waits at most `wait` for room in `to`'s queue. Rights are released
/// after a send that was handed back (see `Buffer::after_send`).
pub(crate) fn send(
    to: &SendRight,
    id: i32,
    body: &[u8],
    reply: Option<&ReceiveRight>,
    wait: Duration,
) -> Result<(), MachError> {
    let (local, kind) = reply.map_or((MACH_PORT_NULL, 0), |port| (port.0, MAKE_SEND_ONCE));
    let mut message = Buffer::new();
    let size = message.simple(msgh_bits(COPY_SEND, kind), to.0, local, id, body)?;
    // SAFETY: the buffer holds a well-formed message of `size` bytes and
    // lives across the call; the rights it names are this process's.
    let code = unsafe {
        mach_msg(
            message.as_mut_ptr(),
            MACH_SEND_MSG | MACH_SEND_TIMEOUT,
            size,
            0,
            MACH_PORT_NULL,
            millis(wait),
            MACH_PORT_NULL,
        )
    };
    message.after_send(code)
}

/// Answers on `to` with `id`, `body` and a copy of `entry`'s send right.
/// `to` is moved into the message before the call, whatever happens; a
/// send-once destination is not held back by a queue limit, so the send
/// has no timeout. After an error the rights are released only where the
/// message was handed back whole (see `Buffer::after_send`); `entry`'s
/// own right is copied, never moved, and never touched.
pub(crate) fn answer(
    to: ReplyRight,
    id: i32,
    body: &[u8],
    entry: &MemoryEntry,
) -> Result<(), MachError> {
    if body.len() > BODY_MAX {
        return Err(MachError::TooLarge);
    }
    let mut message = Buffer::new();
    let size = message.complex(
        msgh_bits(MOVE_SEND_ONCE, 0),
        to.into_raw(),
        id,
        (entry.port.0, COPY_SEND),
        body,
    );
    // SAFETY: the buffer holds a well-formed complex message of `size`
    // bytes and lives across the call.
    let code = unsafe {
        mach_msg(
            message.as_mut_ptr(),
            MACH_SEND_MSG,
            size,
            0,
            MACH_PORT_NULL,
            0,
            MACH_PORT_NULL,
        )
    };
    message.after_send(code)
}

/// One message on `on`, with its audit trailer; waits at most `wait`.
pub(crate) fn receive(on: &ReceiveRight, wait: Duration) -> Result<Received, MachError> {
    let mut message = Buffer::new();
    // SAFETY: the buffer is `BUFFER_LEN` writable bytes, aligned, and lives
    // across the call; `on` is a receive right this process holds.
    let code = unsafe {
        mach_msg(
            message.as_mut_ptr(),
            MACH_RCV_MSG | MACH_RCV_TIMEOUT | RCV_AUDIT_TRAILER,
            0,
            BUFFER_LEN as u32,
            on.0,
            millis(wait),
            MACH_PORT_NULL,
        )
    };
    match classify(code) {
        Outcome::Success => Ok(message.take()),
        // A message whose header or body could not be copied out whole is
        // in the buffer as far as it came: dropped like any refused shape,
        // so a waiting host counts it and waits on.
        Outcome::Dropped => Ok(message.dropped()),
        Outcome::TimedOut => Err(MachError::TimedOut),
        Outcome::TooLarge => Err(MachError::TooLarge),
        Outcome::HandedBack | Outcome::Failed(_) => Err(MachError::Kernel(code)),
    }
}

/// Fresh random bytes from the system, or `None`.
pub(crate) fn random_bytes() -> Option<[u8; 16]> {
    let mut bytes = [0u8; 16];
    // SAFETY: `bytes` is 16 writable bytes, within `getentropy`'s limit
    // of 256.
    let code = unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
    (code == 0).then_some(bytes)
}

/// The kernel's page size (16 KiB on arm64; read, not assumed).
pub(crate) fn page_size() -> usize {
    // SAFETY: a read of the kernel's page size, set before `main` and
    // never changed.
    unsafe { libc::vm_page_size }
}

impl MemoryEntry {
    /// A new entry of at least `len` bytes, rounded up to whole pages; the
    /// kernel's own size is the one kept and stated to the peer.
    pub(crate) fn new(len: usize) -> Result<MemoryEntry, MachError> {
        let rounded = len
            .checked_next_multiple_of(page_size())
            .ok_or(MachError::TooLarge)?;
        let mut size = rounded as u64;
        let mut port = MACH_PORT_NULL;
        // SAFETY: valid out-pointers; no parent entry; the kernel creates a
        // new object and one send right to its port.
        checked(unsafe {
            mach_make_memory_entry_64(
                task(),
                &mut size,
                0,
                MAP_MEM_NAMED_CREATE | VM_PROT_READ | VM_PROT_WRITE,
                &mut port,
                MACH_PORT_NULL,
            )
        })?;
        let port = SendRight(port);
        let len = usize::try_from(size).map_err(|_| MachError::TooLarge)?;
        Ok(MemoryEntry { port, len })
    }

    /// An entry received from a peer, stated to be `len` bytes. Nothing is
    /// believed yet: a smaller entry fails to [`map`](Self::map).
    pub(crate) fn from_received(port: SendRight, len: usize) -> MemoryEntry {
        MemoryEntry { port, len }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    /// Maps the whole entry, read and write, not inherited by children.
    pub(crate) fn map(&self) -> Result<Mapping, MachError> {
        let mut addr = 0u64;
        // SAFETY: `addr` is a valid out-pointer; the kernel chooses the
        // place; the call fails, mapping nothing, when the entry is smaller
        // than `len`.
        checked(unsafe {
            mach_vm_map(
                task(),
                &mut addr,
                self.len as u64,
                0,
                VM_FLAGS_ANYWHERE,
                self.port.0,
                0,
                0,
                VM_PROT_READ | VM_PROT_WRITE,
                VM_PROT_READ | VM_PROT_WRITE,
                VM_INHERIT_NONE,
            )
        })?;
        let mapping = Mapping {
            addr: addr as usize,
            len: self.len,
        };
        Ok(mapping)
    }
}

impl Mapping {
    /// The mapping as words. Sound because the mapping is page-aligned,
    /// lives as long as `self`, and every access from either process goes
    /// through `AtomicU64`; nothing read is trusted.
    pub(crate) fn words(&self) -> &[AtomicU64] {
        // SAFETY: `addr` is page-aligned (so aligned for `AtomicU64`) and
        // `len` bytes are mapped read-write until `self` drops; `AtomicU64`
        // has `u64`'s layout and every bit pattern is a valid value;
        // concurrent writers (the peer) are fine for atomics.
        unsafe { std::slice::from_raw_parts(self.addr as *const AtomicU64, self.len / 8) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: unmaps exactly the range `map` mapped; no borrow of
        // `words` outlives `self`.
        unsafe { mach_vm_deallocate(task(), self.addr as u64, self.len as u64) };
    }
}

/// One message buffer, large enough for this protocol's largest message
/// and the audit trailer.
#[repr(C, align(8))]
struct Buffer([u8; BUFFER_LEN]);

impl Buffer {
    fn new() -> Buffer {
        Buffer([0; BUFFER_LEN])
    }

    fn as_mut_ptr(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }

    fn word(&self, at: usize) -> u32 {
        let mut bytes = [0; 4];
        bytes.copy_from_slice(&self.0[at..at + 4]);
        u32::from_ne_bytes(bytes)
    }

    fn put(&mut self, at: usize, value: u32) {
        self.0[at..at + 4].copy_from_slice(&value.to_ne_bytes());
    }

    /// The header; returns the message's size (body padded to words).
    fn header(
        &mut self,
        bits: u32,
        body_at: usize,
        body: &[u8],
        remote: u32,
        local: u32,
        id: i32,
    ) -> u32 {
        let size = body_at + body.len().next_multiple_of(4);
        self.put(0, bits);
        self.put(4, size as u32);
        self.put(8, remote);
        self.put(12, local);
        self.put(20, id as u32);
        self.0[body_at..body_at + body.len()].copy_from_slice(body);
        size as u32
    }

    fn simple(
        &mut self,
        bits: u32,
        remote: u32,
        local: u32,
        id: i32,
        body: &[u8],
    ) -> Result<u32, MachError> {
        if body.len() > BODY_MAX {
            return Err(MachError::TooLarge);
        }
        Ok(self.header(bits, HEADER_LEN, body, remote, local, id))
    }

    /// A complex message with one port descriptor; `body` is at most
    /// [`BODY_MAX`] (checked by the caller before it gave up any right).
    fn complex(&mut self, bits: u32, remote: u32, id: i32, port: (u32, u32), body: &[u8]) -> u32 {
        let size = self.header(
            bits | MACH_MSGH_BITS_COMPLEX,
            COMPLEX_BODY_START,
            body,
            remote,
            0,
            id,
        );
        self.put(HEADER_LEN, 1);
        self.put(HEADER_LEN + 4, port.0);
        self.0[DISPOSITION_AT] = port.1 as u8;
        self.0[DESCRIPTOR_TYPE_AT] = MACH_MSG_PORT_DESCRIPTOR;
        size
    }

    /// The result of a send of this buffer, releasing what this process
    /// still owns after a failure, by Apple's own rule (libsyscall
    /// `mach_msg.c`, `mach_msg_server_is_recoverable_send_error` and
    /// `mach_msg_server_consume_unsent_message`). Only after an invalid
    /// destination, a timeout or an interruption is the message the
    /// sender's again with every right in it: then the local (reply) right
    /// is released by hand when it is a moved send or send-once right,
    /// because `mach_msg_destroy` does not look at the local field, and
    /// the rest by `mach_msg_destroy`. After any other error nothing is
    /// released: when the body's copy-in fails after the header's, the
    /// kernel has itself destroyed the header's rights (a moved reply
    /// right included), and releasing that name again could release
    /// another right that has since been given the same name.
    ///
    /// Unlike Apple's function, which compares the code exactly, the code
    /// is read here with its modifier bits masked off ([`classify`]). That
    /// is safe: a modifier bit says that some copy-out ran short of space,
    /// and a name whose copy-out failed comes back null or dead, which the
    /// releases here skip. The kernel itself compares a masked code where
    /// it handles the receive body error.
    ///
    /// The accepted cost: after a header copy-in error other than an
    /// invalid destination (which the well-formed messages of this module
    /// do not cause), a moved reply right stays in this process until it
    /// ends. So it does after `MACH_SEND_NO_BUFFER`, which has two origins,
    /// only one of which hands the message back; they cannot be told apart,
    /// so nothing is released. In `answer` the moved reply right can then
    /// stay until the process ends, and the requester waits out its own
    /// bound.
    fn after_send(&mut self, code: kern_return_t) -> Result<(), MachError> {
        let error = match classify(code) {
            Outcome::Success => return Ok(()),
            Outcome::TimedOut => MachError::TimedOut,
            Outcome::HandedBack => MachError::Kernel(code),
            _ => return Err(MachError::Kernel(code)),
        };
        let local = self.word(12);
        let local_kind = (self.word(0) >> 8) & 0x1f;
        if (local_kind == PORT_SEND || local_kind == PORT_SEND_ONCE) && names_a_right(local) {
            deallocate(local);
        }
        self.destroy();
        Err(error)
    }

    /// Releases every right the message in the buffer holds in its remote
    /// field and its descriptors.
    fn destroy(&mut self) {
        counted_release();
        // SAFETY: the buffer holds a message whose header and descriptors
        // the kernel wrote (received, or handed back after a failed send),
        // or that this module composed with rights this process holds.
        unsafe { mach_msg_destroy(self.as_mut_ptr()) };
    }

    fn sender(&self) -> Option<AuditToken> {
        let at = (self.word(4) as usize).next_multiple_of(4);
        if at + AUDIT_TRAILER_LEN > BUFFER_LEN || (self.word(at + 4) as usize) < AUDIT_TRAILER_LEN {
            return None;
        }
        let mut token = [0u32; 8];
        for (i, word) in token.iter_mut().enumerate() {
            *word = self.word(at + AUDIT_TOKEN_OFFSET + 4 * i);
        }
        Some(AuditToken(token))
    }

    /// The received message as owned parts, or, for any other shape, the
    /// message destroyed and an id of zero.
    fn take(&mut self) -> Received {
        match self.accepted() {
            Some(received) => received,
            None => self.dropped(),
        }
    }

    /// The message destroyed with every right in it, as id zero.
    fn dropped(&mut self) -> Received {
        let sender = self.sender().unwrap_or(AuditToken([0; 8]));
        self.destroy();
        Received {
            id: 0,
            body: Body {
                bytes: [0; BODY_MAX],
                len: 0,
            },
            sender,
            reply: None,
            entry: None,
        }
    }

    /// Owners are made only once the whole shape has passed.
    fn accepted(&self) -> Option<Received> {
        let bits = self.word(0);
        let size = self.word(4) as usize;
        if !(HEADER_LEN..=MESSAGE_MAX).contains(&size) || bits & 0x001f_0000 != 0 {
            return None;
        }
        let reply_name = self.word(8);
        let reply = match bits & 0x1f {
            0 => None,
            PORT_SEND_ONCE => Some(reply_name).filter(|&name| names_a_right(name)),
            _ => return None,
        };
        let (body_at, entry) = if bits & MACH_MSGH_BITS_COMPLEX == 0 {
            (HEADER_LEN, None)
        } else {
            let one_send_right = size >= COMPLEX_BODY_START
                && self.word(HEADER_LEN) == 1
                && u32::from(self.0[DISPOSITION_AT]) == PORT_SEND
                && self.0[DESCRIPTOR_TYPE_AT] == MACH_MSG_PORT_DESCRIPTOR;
            if !one_send_right {
                return None;
            }
            let name = self.word(HEADER_LEN + 4);
            (
                COMPLEX_BODY_START,
                Some(name).filter(|&name| names_a_right(name)),
            )
        };
        let len = size - body_at;
        if len > BODY_MAX {
            return None;
        }
        let sender = self.sender()?;
        let mut bytes = [0; BODY_MAX];
        bytes[..len].copy_from_slice(&self.0[body_at..size]);
        Some(Received {
            id: self.word(20) as i32,
            body: Body { bytes, len },
            sender,
            reply: reply.map(ReplyRight),
            entry: entry.map(SendRight),
        })
    }
}

// What the tests need to build malformed messages and to see the rights a
// port holds; never compiled into the product.

#[cfg(test)]
pub(crate) const SEND_TIMED_OUT: kern_return_t = MACH_SEND_TIMED_OUT;
#[cfg(test)]
pub(crate) const KERN_INVALID_NAME: kern_return_t = 15;
#[cfg(test)]
pub(crate) const NOTIFY_NO_SENDERS: i32 = 0o106;
#[cfg(test)]
pub(crate) const NOTIFY_DEAD_NAME: i32 = 0o110;

#[cfg(test)]
unsafe extern "C" {
    fn mach_port_insert_right(
        task: mach_port_t,
        name: mach_port_t,
        poly: mach_port_t,
        poly_poly: u32,
    ) -> kern_return_t;
    fn mach_port_extract_right(
        task: mach_port_t,
        name: mach_port_t,
        msgt_name: u32,
        poly: *mut mach_port_t,
        poly_poly: *mut u32,
    ) -> kern_return_t;
    fn mach_port_type(task: mach_port_t, name: mach_port_t, ptype: *mut u32) -> kern_return_t;
    fn mach_port_get_refs(
        task: mach_port_t,
        name: mach_port_t,
        right: u32,
        refs: *mut u32,
    ) -> kern_return_t;
    fn mach_port_get_attributes(
        task: mach_port_t,
        name: mach_port_t,
        flavor: c_int,
        info: *mut u32,
        count: *mut u32,
    ) -> kern_return_t;
    fn mach_port_set_attributes(
        task: mach_port_t,
        name: mach_port_t,
        flavor: c_int,
        info: *const u32,
        count: u32,
    ) -> kern_return_t;
    fn mach_port_request_notification(
        task: mach_port_t,
        name: mach_port_t,
        msgid: i32,
        sync: u32,
        notify: mach_port_t,
        notify_poly: u32,
        previous: *mut mach_port_t,
    ) -> kern_return_t;
}

/// Any message, for the tests: a destination and its disposition, a reply
/// right and its disposition, an id, a body of any length and any number
/// of port descriptors (complex when there is one or more).
#[cfg(test)]
pub(crate) struct RawMessage<'a> {
    pub(crate) to: mach_port_t,
    pub(crate) to_kind: u32,
    pub(crate) reply: mach_port_t,
    pub(crate) reply_kind: u32,
    pub(crate) id: i32,
    pub(crate) body: &'a [u8],
    pub(crate) ports: &'a [(mach_port_t, u32)],
    /// When not empty, one out-of-line memory descriptor after the ports,
    /// copied virtually from these bytes.
    pub(crate) ool: &'a [u8],
}

#[cfg(test)]
impl RawMessage<'_> {
    pub(crate) fn simple(to: mach_port_t, id: i32) -> RawMessage<'static> {
        RawMessage {
            to,
            to_kind: COPY_SEND,
            reply: MACH_PORT_NULL,
            reply_kind: 0,
            id,
            body: &[],
            ports: &[],
            ool: &[],
        }
    }
}

/// Sends `message` with a zero wait; returns the kernel's code. Rights
/// handed back by a timed-out send are released.
#[cfg(test)]
pub(crate) fn send_raw(message: &RawMessage<'_>) -> kern_return_t {
    let mut words: Vec<u32> = vec![0; 6];
    let mut bits = msgh_bits(message.to_kind, message.reply_kind);
    let descriptors = message.ports.len() + usize::from(!message.ool.is_empty());
    if descriptors > 0 {
        bits |= MACH_MSGH_BITS_COMPLEX;
        words.push(descriptors as u32);
        for &(name, kind) in message.ports {
            words.extend([
                name,
                0,
                (kind << 16) | (u32::from(MACH_MSG_PORT_DESCRIPTOR) << 24),
            ]);
        }
        if !message.ool.is_empty() {
            // `mach_msg_ool_descriptor_t` on a 64-bit process: the address,
            // the deallocate, copy (1: virtual copy), pad and type (1:
            // out-of-line) bytes, then the size.
            let address = message.ool.as_ptr() as u64;
            words.extend([
                address as u32,
                (address >> 32) as u32,
                (1 << 8) | (1 << 24),
                message.ool.len() as u32,
            ]);
        }
    }
    for chunk in message.body.chunks(4) {
        let mut bytes = [0; 4];
        bytes[..chunk.len()].copy_from_slice(chunk);
        words.push(u32::from_ne_bytes(bytes));
    }
    let size = (words.len() * 4) as u32;
    words[0] = bits;
    words[1] = size;
    words[2] = message.to;
    words[3] = message.reply;
    words[5] = message.id as u32;
    // SAFETY: `words` holds a message of `size` bytes as the test built it;
    // the kernel checks every right it names.
    let code = unsafe {
        mach_msg(
            words.as_mut_ptr().cast(),
            MACH_SEND_MSG | MACH_SEND_TIMEOUT,
            size,
            0,
            MACH_PORT_NULL,
            0,
            MACH_PORT_NULL,
        )
    };
    // As in `Buffer::after_send`.
    if matches!(classify(code), Outcome::TimedOut | Outcome::HandedBack) {
        let local_kind = (words[0] >> 8) & 0x1f;
        if (local_kind == PORT_SEND || local_kind == PORT_SEND_ONCE) && names_a_right(words[3]) {
            deallocate(words[3]);
        }
        counted_release();
        // SAFETY: the kernel handed the message back; its rights are ours.
        unsafe { mach_msg_destroy(words.as_mut_ptr().cast()) };
    }
    code
}

#[cfg(test)]
impl ReceiveRight {
    pub(crate) fn name(&self) -> mach_port_t {
        self.0
    }

    pub(crate) fn into_raw(self) -> mach_port_t {
        let name = self.0;
        std::mem::forget(self);
        name
    }
}

#[cfg(test)]
impl SendRight {
    pub(crate) fn name(&self) -> mach_port_t {
        self.0
    }

    /// An owner for `name` whatever it denotes, to make a call fail on a
    /// right that is not there (its drop then fails harmlessly).
    pub(crate) fn from_name(name: mach_port_t) -> SendRight {
        SendRight(name)
    }
}

#[cfg(test)]
impl ReplyRight {
    pub(crate) fn name(&self) -> mach_port_t {
        self.0
    }
}

/// A send right to `on`, made from its receive right.
#[cfg(test)]
pub(crate) fn make_send(on: &ReceiveRight) -> Result<SendRight, MachError> {
    // SAFETY: `on` is a receive right this process holds.
    checked(unsafe { mach_port_insert_right(task(), on.0, on.0, MAKE_SEND) })?;
    Ok(SendRight(on.0))
}

/// A send-once right to `on`, made from its receive right.
#[cfg(test)]
pub(crate) fn make_send_once(on: &ReceiveRight) -> Result<ReplyRight, MachError> {
    let (mut name, mut kind) = (MACH_PORT_NULL, 0);
    // SAFETY: `on` is a receive right this process holds; valid
    // out-pointers.
    checked(unsafe {
        mach_port_extract_right(task(), on.0, MAKE_SEND_ONCE, &mut name, &mut kind)
    })?;
    Ok(ReplyRight(name))
}

/// The rights `name` denotes in this process, or the kernel's error.
#[cfg(test)]
pub(crate) fn port_type(name: mach_port_t) -> Result<u32, kern_return_t> {
    let mut kind = 0;
    // SAFETY: a valid out-pointer; any name may be asked about.
    let code = unsafe { mach_port_type(task(), name, &mut kind) };
    if code == KERN_SUCCESS {
        Ok(kind)
    } else {
        Err(code)
    }
}

/// The user references of the send right `name` denotes.
#[cfg(test)]
pub(crate) fn send_refs(name: mach_port_t) -> u32 {
    let mut refs = 0;
    // SAFETY: a valid out-pointer; any name may be asked about.
    unsafe { mach_port_get_refs(task(), name, 0, &mut refs) };
    refs
}

/// How many send-once rights to `on` exist anywhere (`mps_sorights` of
/// `MACH_PORT_RECEIVE_STATUS`, `mach/port.h`).
#[cfg(test)]
pub(crate) fn send_once_rights(on: &ReceiveRight) -> u32 {
    let mut status = [0u32; 10];
    let mut count = status.len() as u32;
    // SAFETY: `status` has room for `count` words, the size of
    // `mach_port_status_t`.
    unsafe { mach_port_get_attributes(task(), on.0, 2, status.as_mut_ptr(), &mut count) };
    status[5]
}

/// Asks for notice `id` about `name`, sent to `notify`. The threshold of
/// one keeps a no-senders request from firing at once on a port that has
/// never had a sender.
#[cfg(test)]
pub(crate) fn request_notification(
    name: mach_port_t,
    id: i32,
    notify: &ReceiveRight,
) -> kern_return_t {
    let mut previous = MACH_PORT_NULL;
    // SAFETY: `notify` is a receive right this process holds; a valid
    // out-pointer.
    unsafe {
        mach_port_request_notification(task(), name, id, 1, notify.0, MAKE_SEND_ONCE, &mut previous)
    }
}

/// Sets the queue limit of the port whose receive right `name` denotes in
/// this process (`MACH_PORT_LIMITS_INFO`, `mach/port.h`): a checked-in
/// endpoint queues fewer messages than a test may need to line up.
#[cfg(test)]
pub(crate) fn set_queue_limit(name: mach_port_t, limit: u32) -> kern_return_t {
    // SAFETY: `limit` is the one word of `mach_port_limits_t`, read by the
    // call while it lives.
    unsafe { mach_port_set_attributes(task(), name, 1, &limit, 1) }
}
