// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport's only FFI: owners for handles, descriptors and
//! mapped views; creating the named objects, and opening a section by name
//! (the reader watch's look at whether `Frames` exists); waiting, setting, the
//! performance counter; the token's user and integrity level, and whether
//! the thread impersonates; and the two registry keys of Garim Camera's own
//! registration.
//!
//! Every other file of the transport uses the safe surface here. Shared
//! words of a mapping are reached only as `&AtomicU32` (`AtomicU32::from_ptr`'s
//! contract: aligned, valid for the view's life, never accessed with another
//! size or non-atomically); no `&[u8]` or `&mut` to mapped bytes exists. The
//! pixels and the stamp are plain writes through `&mut FramesView`, which
//! hands out no reference to their bytes.

#![deny(clippy::undocumented_unsafe_blocks)]

use std::ptr::NonNull;
use std::sync::atomic::AtomicU32;

use ::windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
    ERROR_INVALID_HANDLE, ERROR_INVALID_PARAMETER, ERROR_NO_TOKEN, ERROR_SUCCESS, GetLastError,
    HANDLE, HLOCAL, INVALID_HANDLE_VALUE, LocalFree, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
    WIN32_ERROR,
};
use ::windows::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use ::windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER,
    TokenIntegrityLevel, TokenUser,
};
use ::windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, SECTION_QUERY, UnmapViewOfFile,
};
use ::windows::Win32::System::Performance::QueryPerformanceCounter;
use ::windows::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, KEY_QUERY_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_EXPAND_SZ,
    REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use ::windows::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, GetCurrentThread, OpenProcessToken, OpenThreadToken, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};
use ::windows::core::{PCWSTR, PWSTR};

use super::layout::{
    FRAMES_HEADER_SIZE, FRAMES_SECTION_SIZE, HEIGHT, READERS_SECTION_SIZE, ROW_STRIDE, SLOT_COUNT,
    SLOT_HEADER_SIZE, SLOT_OFFSET_SEQUENCE, SLOT_OFFSET_STAMP, SLOT_SIZE,
};
use super::registered::ViewAnswer;
use super::watch_plan::{Exists, exists_from};

/// A Win32 error code (`GetLastError`), for the log and the tests.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct SysError(pub u32);

/// The bytes of one slot's pixels.
pub(super) const PIXEL_BYTES: usize = HEIGHT as usize * ROW_STRIDE as usize;

/// Words in the frames header.
const HEADER_WORDS: usize = FRAMES_HEADER_SIZE as usize / 4;

/// Words in the readers section: its header and the records.
pub(super) const TABLE_WORDS: usize = READERS_SECTION_SIZE as usize / 4;

pub(super) use super::watch_plan::MEDIUM_RID;

/// The error codes a create call returns when its name is held.
/// `ERROR_ALREADY_EXISTS` with a handle: an object of the same kind whose
/// descriptor grants what the call asks (Microsoft, `CreateFileMappingW`).
/// `ERROR_ACCESS_DENIED`: one whose descriptor refuses it, since a create
/// on an existing name opens it asking for all access (Microsoft,
/// `CreateEventW`: it "requests the EVENT_ALL_ACCESS access right"), which
/// the transport's own descriptors refuse. `ERROR_INVALID_HANDLE`: an
/// object of another kind (Microsoft, `CreateFileMappingW`: such objects
/// "share the same namespace"). All three measured on Windows 11 on ARM.
const TAKEN: [WIN32_ERROR; 3] = [
    ERROR_ALREADY_EXISTS,
    ERROR_ACCESS_DENIED,
    ERROR_INVALID_HANDLE,
];

/// A kernel handle, closed once when dropped; never cloned.
#[derive(Debug)]
pub(super) struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle was returned open by a create or open call and
        // is owned by this value alone, so it is closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: a kernel handle belongs to the process, not to a thread; any
// thread may use it and the one owner closes it once.
unsafe impl Send for Handle {}
// SAFETY: every call made through `&Handle` (map, set, wait) is a kernel
// call that several threads may make at once on one handle.
unsafe impl Sync for Handle {}

/// What a create call found.
#[derive(Debug)]
pub(super) enum Created {
    /// The object was made by this call, with the descriptor given.
    New(Handle),
    /// The name was held; any handle returned was closed.
    Exists,
}

/// A security descriptor from `ConvertStringSecurityDescriptorToSecurityDescriptorW`,
/// freed with `LocalFree`.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Descriptor {
    fn from_sddl(sddl: &[u16]) -> Result<Descriptor, SysError> {
        let sddl = terminated(sddl)?;
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` is NUL-terminated and outlives the call; the out
        // pointer is a writable local.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut descriptor,
                None,
            )
        }
        .map_err(|error| SysError(code_of(&error)))?;
        Ok(Descriptor(descriptor))
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: false.into(),
        }
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated by the conversion call, which
        // says to free it with `LocalFree`, and is freed once.
        let _ = unsafe { LocalFree(Some(HLOCAL(self.0.0))) };
    }
}

/// A wide string as a `PCWSTR`, refused unless it ends in NUL.
fn terminated(wide: &[u16]) -> Result<PCWSTR, SysError> {
    if wide.last() == Some(&0) {
        Ok(PCWSTR(wide.as_ptr()))
    } else {
        Err(SysError(ERROR_INVALID_PARAMETER.0))
    }
}

/// The Win32 code inside an error the `windows` crate made from
/// `GetLastError` (`HRESULT_FROM_WIN32`), without calling anything that
/// could change the thread's last error.
fn code_of(error: &::windows::core::Error) -> u32 {
    let code = error.code().0.cast_unsigned();
    if code & 0xFFFF_0000 == 0x8007_0000 {
        code & 0xFFFF
    } else {
        code
    }
}

/// A create call's result and the last error read straight after it.
fn created_or_taken(
    result: ::windows::core::Result<HANDLE>,
    last: WIN32_ERROR,
) -> Result<Created, SysError> {
    match result {
        Ok(handle) => {
            let handle = Handle(handle);
            if last == ERROR_ALREADY_EXISTS {
                Ok(Created::Exists)
            } else {
                Ok(Created::New(handle))
            }
        }
        Err(error) => {
            let code = code_of(&error);
            if TAKEN.contains(&WIN32_ERROR(code)) {
                Ok(Created::Exists)
            } else {
                Err(SysError(code))
            }
        }
    }
}

/// Creates a pagefile-backed section of `len` bytes named `name` with the
/// descriptor `sddl` (both NUL-terminated). Create, then the last error at
/// once, never open-then-create: create-or-open is one kernel operation
/// (Microsoft, `OBJECT_ATTRIBUTES`: `OBJ_OPENIF`). A held name is
/// `Exists`; any other failure its code.
pub(super) fn create_section(name: &[u16], len: u64, sddl: &[u16]) -> Result<Created, SysError> {
    let name = terminated(name)?;
    let descriptor = Descriptor::from_sddl(sddl)?;
    let attributes = descriptor.attributes();
    let (high, low) = ((len >> 32) as u32, len as u32);
    // SAFETY: the name and the attributes, with the descriptor they point
    // to, outlive the call; `INVALID_HANDLE_VALUE` asks for a
    // pagefile-backed section. The last error is cleared before and read
    // straight after, with no call in between.
    let (result, last) = unsafe {
        SetLastError(WIN32_ERROR(0));
        let result = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            Some(&attributes),
            PAGE_READWRITE,
            high,
            low,
            name,
        );
        (result, GetLastError())
    };
    created_or_taken(result, last)
}

/// Opens the section `name` asking for `access` (`FILE_MAP_*` or
/// `SECTION_QUERY`): the tests open it as the filter will, and
/// [`section_exists`] looks at the name with it. Any failure is its code.
pub(super) fn open_section(name: &[u16], access: u32) -> Result<Handle, SysError> {
    let name = terminated(name)?;
    // SAFETY: a NUL-terminated name that outlives the call; the handle
    // returned is owned by the `Handle` made from it.
    unsafe { OpenFileMappingW(access, false, name) }
        .map(Handle)
        .map_err(|error| SysError(code_of(&error)))
}

/// Whether an object has the name `name`: an open of a section by that
/// name for `SECTION_QUERY` alone, whose handle is closed at once; nothing
/// is mapped or read. Decided by [`exists_from`]: only
/// `ERROR_FILE_NOT_FOUND` is absent, every other answer (an object that
/// opens or refuses, another kind of object, a name that is not
/// NUL-terminated) present.
pub(super) fn section_exists(name: &[u16]) -> Exists {
    exists_from(
        open_section(name, SECTION_QUERY.0)
            .err()
            .map(|error| error.0),
    )
}

/// Creates an auto-reset, unset event named `name` with the descriptor
/// `sddl`; as [`create_section`] for a held name and failures.
pub(super) fn create_event(name: &[u16], sddl: &[u16]) -> Result<Created, SysError> {
    let name = terminated(name)?;
    let descriptor = Descriptor::from_sddl(sddl)?;
    let attributes = descriptor.attributes();
    // SAFETY: as in `create_section`.
    let (result, last) = unsafe {
        SetLastError(WIN32_ERROR(0));
        let result = CreateEventW(Some(&attributes), false, false, name);
        (result, GetLastError())
    };
    created_or_taken(result, last)
}

/// An unnamed, manual-reset, unset event: the worker's stop event, which no
/// other process can open, set or consume.
pub(super) fn private_event() -> Result<Handle, SysError> {
    // SAFETY: no attributes and no name; the handle returned is owned here.
    unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
        .map(Handle)
        .map_err(|error| SysError(code_of(&error)))
}

/// Sets `event`.
pub(super) fn set(event: &Handle) -> Result<(), SysError> {
    // SAFETY: an open event handle owned by `event`.
    unsafe { SetEvent(event.0) }.map_err(|error| SysError(code_of(&error)))
}

/// Which of two handles a wait returned on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Waited {
    /// `first` was signalled; it wins when both are.
    First,
    /// `second` was signalled and `first` was not.
    Second,
    /// Neither within the time.
    TimedOut,
    /// The wait failed, with this code.
    Failed(u32),
}

/// Waits up to `ms` for either handle. `WaitForMultipleObjects` reports the
/// lowest signalled index, so `first` cannot be starved by `second`.
pub(super) fn wait_two(first: &Handle, second: &Handle, ms: u32) -> Waited {
    // SAFETY: both handles are open and owned by values the caller holds
    // across the call, so neither is closed during the wait (closing one
    // while waited on is undefined, Microsoft, `WaitForMultipleObjects`).
    let event = unsafe { WaitForMultipleObjects(&[first.0, second.0], false, ms) };
    match event {
        WAIT_TIMEOUT => Waited::TimedOut,
        _ if event == WAIT_OBJECT_0 => Waited::First,
        _ if event.0 == WAIT_OBJECT_0.0 + 1 => Waited::Second,
        // SAFETY: reads this thread's last error, set by the failed wait.
        _ => Waited::Failed(unsafe { GetLastError() }.0),
    }
}

/// Waits up to `ms` for `handle`: `First` when it is signalled.
pub(super) fn wait_one(handle: &Handle, ms: u32) -> Waited {
    // SAFETY: the handle is open and owned by a value the caller holds
    // across the call, so it is not closed during the wait.
    let event = unsafe { WaitForSingleObject(handle.0, ms) };
    match event {
        WAIT_TIMEOUT => Waited::TimedOut,
        _ if event == WAIT_OBJECT_0 => Waited::First,
        // SAFETY: reads this thread's last error, set by the failed wait.
        _ => Waited::Failed(unsafe { GetLastError() }.0),
    }
}

/// `QueryPerformanceCounter` in raw ticks: the stamp's clock, which
/// Microsoft documents as consistent across processes. Never fails on
/// Windows XP and later (Microsoft); a failure would read 0, which the
/// filter's freshness check refuses.
pub(super) fn counter() -> u64 {
    let mut ticks = 0_i64;
    // SAFETY: a valid, writable local.
    let read = unsafe { QueryPerformanceCounter(&mut ticks) };
    read.map_or(0, |()| u64::try_from(ticks).unwrap_or(0))
}

/// The token the transport's creates are checked against: the thread's
/// while it impersonates, else the process's. Microsoft, "Access Tokens":
/// "By default, the system uses the primary token when a thread of the
/// process interacts with a securable object. ... Impersonation allows the
/// thread to interact with securable objects using the client's security
/// context"; "Owner of a New Object": the default owner comes "from the
/// primary or impersonation token of the creating process". Measured: a
/// thread impersonating at low integrity is refused a medium label (error
/// 1314), so the level that matters is the thread's.
fn effective_token() -> Result<Handle, SysError> {
    thread_token()?.map_or_else(process_token, Ok)
}

/// The calling thread's own token, `None` when it does not impersonate
/// (`OpenThreadToken` answers `ERROR_NO_TOKEN`, Microsoft).
fn thread_token() -> Result<Option<Handle>, SysError> {
    let mut token = HANDLE::default();
    // SAFETY: a pseudo-handle and a writable local; the access check is made
    // against the process (`OpenAsSelf`), so an impersonating thread at a
    // lower level can still read its own token.
    match unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token) } {
        Ok(()) => Ok(Some(Handle(token))),
        Err(error) if code_of(&error) == ERROR_NO_TOKEN.0 => Ok(None),
        Err(error) => Err(SysError(code_of(&error))),
    }
}

fn process_token() -> Result<Handle, SysError> {
    let mut token = HANDLE::default();
    // SAFETY: a pseudo-handle and a writable local.
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }
        .map_err(|error| SysError(code_of(&error)))?;
    Ok(Handle(token))
}

/// Whether the calling thread impersonates (has a token of its own).
pub(super) fn impersonating() -> Result<bool, SysError> {
    Ok(thread_token()?.is_some())
}

/// One token information class into a buffer aligned for any of its
/// structures.
fn token_information(token: &Handle, class: TOKEN_INFORMATION_CLASS) -> Result<Vec<u64>, SysError> {
    let mut needed = 0_u32;
    // SAFETY: asks for the size only; the out pointer is a writable local.
    // The call fails with "insufficient buffer" by design, so its result is
    // not used.
    let _ = unsafe { GetTokenInformation(token.0, class, None, 0, &mut needed) };
    let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
    let len = u32::try_from(buffer.len() * 8).map_err(|_| SysError(ERROR_INVALID_PARAMETER.0))?;
    // SAFETY: the buffer is writable for `len` bytes and aligned to 8.
    unsafe {
        GetTokenInformation(
            token.0,
            class,
            Some(buffer.as_mut_ptr().cast()),
            len,
            &mut needed,
        )
    }
    .map_err(|error| SysError(code_of(&error)))?;
    Ok(buffer)
}

/// The effective token's user as a SID string (`S-1-5-21-...`), for the
/// descriptors' owner and entries. Never logged.
pub(super) fn user_sid() -> Result<String, SysError> {
    let buffer = token_information(&effective_token()?, TokenUser)?;
    // SAFETY: the call filled the buffer with a `TOKEN_USER` at its start,
    // whose SID points into the same buffer, alive for this function.
    let sid = unsafe { (*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    sid_text(sid)
}

/// `sid` in the standard `S-R-I-S…` form, never an SDDL alias such as
/// `LA` (Microsoft, "SID Strings": `ConvertSidToStringSid` "always use[s]
/// the standard SID string notation"), so one SID has one text.
fn sid_text(sid: PSID) -> Result<String, SysError> {
    let mut text = PWSTR::null();
    // SAFETY: a valid SID, alive for the call, and a writable local.
    unsafe { ConvertSidToStringSidW(sid, &mut text) }.map_err(|error| SysError(code_of(&error)))?;
    // SAFETY: the conversion returned a NUL-terminated string, read once
    // and freed with `LocalFree` as it says.
    let string = unsafe {
        let string = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        string
    };
    string.map_err(|_| SysError(ERROR_INVALID_PARAMETER.0))
}

/// The effective token's integrity level as its relative identifier
/// (`MEDIUM_RID` for medium).
pub(super) fn integrity_rid() -> Result<u32, SysError> {
    rid_of(&effective_token()?)
}

/// The process token's integrity level, whatever the thread impersonates.
pub(super) fn process_integrity_rid() -> Result<u32, SysError> {
    rid_of(&process_token()?)
}

fn rid_of(token: &Handle) -> Result<u32, SysError> {
    let buffer = token_information(token, TokenIntegrityLevel)?;
    // SAFETY: the call filled the buffer with a `TOKEN_MANDATORY_LABEL`
    // whose SID points into the buffer; an integrity SID has one
    // subauthority at least, and the last one is the level.
    unsafe {
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = u32::from(*GetSidSubAuthorityCount(sid));
        Ok(*GetSidSubAuthority(sid, count.saturating_sub(1)))
    }
}

/// A mapped view, unmapped when dropped.
#[derive(Debug)]
struct Mapping {
    base: NonNull<u8>,
    len: usize,
}

impl Mapping {
    fn new(section: &Handle, access: FILE_MAP, len: u64) -> Result<Mapping, SysError> {
        let len = usize::try_from(len).map_err(|_| SysError(ERROR_INVALID_PARAMETER.0))?;
        // SAFETY: an open section handle; the view's address is owned by the
        // `Mapping` made from it and unmapped once.
        let view = unsafe { MapViewOfFile(section.0, access, 0, 0, len) };
        match NonNull::new(view.Value.cast::<u8>()) {
            Some(base) => Ok(Mapping { base, len }),
            // SAFETY: reads this thread's last error, set by the failed map.
            None => Err(SysError(unsafe { GetLastError() }.0)),
        }
    }

    /// The pointer to `len` bytes at `at`, or `None` past the view.
    fn range(&self, at: usize, len: usize) -> Option<*mut u8> {
        if at.checked_add(len)? > self.len {
            return None;
        }
        // SAFETY: `at + len` is within the view, so the offset stays inside
        // one mapping.
        Some(unsafe { self.base.as_ptr().add(at) })
    }

    /// The 32-bit word at `at`. Only views mapped for writing call this:
    /// an atomic access to a read-only page may fault (`core::sync::atomic`,
    /// "atomic accesses on read-only memory").
    fn word(&self, at: usize) -> Option<&AtomicU32> {
        let word = self.range(at, 4)?.cast::<u32>();
        if !word.is_aligned() {
            return None;
        }
        // SAFETY: in bounds and aligned (checked above); the view is mapped
        // read-write and stays mapped while `&self` lives; every access to
        // this word in this process is through this 32-bit atomic, the
        // filter's are 32-bit interlocked operations or plain reads, and no
        // plain write of this process reaches it (the plain writes take
        // `&mut FramesView` and cover only the stamp and the pixels).
        Some(unsafe { AtomicU32::from_ptr(word) })
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let view = MEMORY_MAPPED_VIEW_ADDRESS {
            Value: self.base.as_ptr().cast(),
        };
        // SAFETY: the address came from `MapViewOfFile` and is unmapped once;
        // no reference into the view outlives the `Mapping`, since every
        // reference handed out borrows it.
        let _ = unsafe { UnmapViewOfFile(view) };
    }
}

/// Byte offset of a slot in `Frames`.
fn slot_at(slot: u32) -> Option<usize> {
    (slot < SLOT_COUNT).then(|| (FRAMES_HEADER_SIZE + slot * SLOT_SIZE) as usize)
}

/// The `Frames` section mapped for writing, owned by the output thread.
/// Not `Send` or `Sync`: it is the only writer of the pixels.
#[derive(Debug)]
pub(super) struct FramesView(Mapping);

/// Maps the whole `Frames` section for writing through its creating handle.
pub(super) fn map_frames(section: &Handle) -> Result<FramesView, SysError> {
    Mapping::new(section, FILE_MAP_WRITE, FRAMES_SECTION_SIZE).map(FramesView)
}

impl FramesView {
    /// Header word `index` (below 16).
    pub(super) fn header_word(&self, index: usize) -> Option<&AtomicU32> {
        (index < HEADER_WORDS).then_some(())?;
        self.0.word(index * 4)
    }

    /// Slot `slot`'s sequence number (slot below 3).
    pub(super) fn sequence(&self, slot: u32) -> Option<&AtomicU32> {
        self.0.word(slot_at(slot)? + SLOT_OFFSET_SEQUENCE as usize)
    }

    /// Copies `bytes`, exactly one picture, into slot `slot`'s pixels;
    /// false, writing nothing, for another length or slot.
    pub(super) fn write_pixels(&mut self, slot: u32, bytes: &[u8]) -> bool {
        let Some(at) = slot_at(slot) else {
            return false;
        };
        if bytes.len() != PIXEL_BYTES {
            return false;
        }
        let Some(pixels) = self.0.range(at + SLOT_HEADER_SIZE as usize, PIXEL_BYTES) else {
            return false;
        };
        // SAFETY: the destination is inside the view and holds the slot's
        // pixels only, which no atomic of this process covers; `bytes` is
        // private memory, so the ranges do not overlap. Readers in other
        // processes may read these bytes while they change: this is the
        // write side of a sequence lock, a plain copy inside the window the
        // odd sequence number opens, as crossbeam-utils 0.8.23 writes
        // (`seq_lock.rs` L50-53, `atomic_cell.rs` L1129). Rust has no atomic
        // copy of a large region (RFC 3301 is open); the reader's two checks
        // of the sequence number discard a read that overlapped this copy.
        // That holds only if the caller fenced after storing the odd
        // number (`FramesWriter::write`); no test can show a missing fence,
        // since a test steps the writer in program order.
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pixels, PIXEL_BYTES) };
        true
    }

    /// Writes slot `slot`'s stamp; false for another slot.
    pub(super) fn write_stamp(&mut self, slot: u32, stamp: u64) -> bool {
        let Some(at) = slot_at(slot) else {
            return false;
        };
        let Some(field) = self.0.range(at + SLOT_OFFSET_STAMP as usize, 8) else {
            return false;
        };
        let field = field.cast::<u64>();
        if !field.is_aligned() {
            return false;
        }
        // SAFETY: inside the view, aligned (checked), and covered by no
        // atomic of this process. A plain 64-bit write in the sequence
        // window, as the pixels, because the filter reads the stamp as one
        // 64-bit value between its checks and mixing access sizes on one
        // location is what the atomic contract forbids.
        unsafe { field.write(stamp.to_le()) };
        true
    }
}

/// The `Readers` section mapped for writing, shared by the output thread
/// and the worker: it gives atomic access to its 72 words and nothing else.
#[derive(Debug)]
pub(super) struct TableView(Mapping);

// SAFETY: the view's address belongs to the process; it is unmapped once
// by its owner, whichever thread drops it.
unsafe impl Send for TableView {}
// SAFETY: `&TableView` reaches the mapping only through `word`, atomic
// accesses that any number of threads may make at once.
unsafe impl Sync for TableView {}

/// Maps the whole `Readers` section for writing.
pub(super) fn map_table(section: &Handle) -> Result<TableView, SysError> {
    Mapping::new(section, FILE_MAP_WRITE, READERS_SECTION_SIZE).map(TableView)
}

impl TableView {
    /// Word `index` of the section (below 72).
    pub(super) fn word(&self, index: usize) -> Option<&AtomicU32> {
        (index < TABLE_WORDS).then_some(())?;
        self.0.word(index * 4)
    }
}

/// A registry view. ARM64 and emulated x64 processes share the 64-bit view
/// (Microsoft, "How emulation works on Arm": x64 apps have no WOW64 layer);
/// x86 processes use the 32-bit view on every 64-bit system. There is no
/// ARM32 view to read: Windows 11 does not run ARM32 programs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum View {
    Native64,
    Wow32,
}

impl View {
    /// The flag that opens a key in this view from a process of either
    /// kind (Microsoft, "Accessing an Alternate Registry View").
    fn flag(self) -> REG_SAM_FLAGS {
        match self {
            View::Native64 => KEY_WOW64_64KEY,
            View::Wow32 => KEY_WOW64_32KEY,
        }
    }
}

/// Where the classes are read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum RegistryRoot {
    /// `HKEY_CLASSES_ROOT`, the merged view of the machine's and the
    /// user's classes that applications and COM resolve through.
    ClassesRoot,
    /// `HKEY_CURRENT_USER\Software\Classes`, where the tests write their
    /// own keys without elevation.
    #[cfg(test)]
    UserClasses,
}

impl RegistryRoot {
    fn key_and_prefix(self) -> (HKEY, &'static str) {
        match self {
            RegistryRoot::ClassesRoot => (HKEY_CLASSES_ROOT, ""),
            #[cfg(test)]
            RegistryRoot::UserClasses => (
                ::windows::Win32::System::Registry::HKEY_CURRENT_USER,
                "Software\\Classes\\",
            ),
        }
    }
}

/// The two keys of one registration, as NUL-terminated UTF-16 built once,
/// so a check allocates nothing: the category's instance key for the
/// class, `CLSID\{category}\Instance\{class}`, which is what applications
/// list cameras from; and the class's server key,
/// `CLSID\{class}\InprocServer32`, which is what COM loads.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct RegistrationKeys {
    root: RegistryRoot,
    instance: Vec<u16>,
    server: Vec<u16>,
}

impl RegistrationKeys {
    /// The keys of `class` in `category` (both GUIDs in braces) under
    /// `root`.
    pub(super) fn new(root: RegistryRoot, category: &str, class: &str) -> RegistrationKeys {
        let (_, prefix) = root.key_and_prefix();
        let wide = |path: String| path.encode_utf16().chain([0]).collect();
        RegistrationKeys {
            root,
            instance: wide(format!("{prefix}CLSID\\{category}\\Instance\\{class}")),
            server: wide(format!("{prefix}CLSID\\{class}\\InprocServer32")),
        }
    }

    #[cfg(test)]
    pub(super) fn instance(&self) -> &[u16] {
        &self.instance
    }

    #[cfg(test)]
    pub(super) fn server(&self) -> &[u16] {
        &self.server
    }
}

/// An open registry key, closed once when dropped.
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: the key was opened by `RegOpenKeyExW` and is owned by this
        // value alone, so it is closed exactly once.
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

/// Opens `path` under `root` in `view` for reading its values: `None` when
/// the key is not there, the Win32 code when the open failed otherwise.
fn open_key(root: HKEY, path: &[u16], view: View) -> Result<Option<Key>, u32> {
    let path = terminated(path).map_err(|error| error.0)?;
    let mut key = HKEY::default();
    // SAFETY: a NUL-terminated path that outlives the call and a writable
    // local; the key returned is owned by the `Key` made from it.
    let status =
        unsafe { RegOpenKeyExW(root, path, None, KEY_QUERY_VALUE | view.flag(), &mut key) };
    match status {
        ERROR_SUCCESS => Ok(Some(Key(key))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        other => Err(other.0),
    }
}

/// What `view` says of the registration `keys` names: present when the
/// instance key exists and the server key's default value is a string
/// (`REG_SZ` or `REG_EXPAND_SZ`) longer than its terminator. Only the
/// value's type and size are asked for: its data, a path, is never read.
/// No file is opened. `ERROR_FILE_NOT_FOUND` from any call reads as absent
/// (a key or the default value is not there); any other failure is its
/// code. Two key opens and one value query, all of them local registry
/// calls, never per frame. Two callers read both views: the transport at
/// each real try of a start (at most once a second), and the reader watch
/// on a scan that found a record while this process's transport of those
/// names is not started, reusing an answer younger than its scan interval
/// (so about once a second at most).
pub(super) fn camera_registration(view: View, keys: &RegistrationKeys) -> ViewAnswer {
    match registration_in(view, keys) {
        Ok(true) => ViewAnswer::Present,
        Ok(false) => ViewAnswer::Absent,
        Err(code) => ViewAnswer::Failed(code),
    }
}

fn registration_in(view: View, keys: &RegistrationKeys) -> Result<bool, u32> {
    let (root, _) = keys.root.key_and_prefix();
    if open_key(root, &keys.instance, view)?.is_none() {
        return Ok(false);
    }
    let Some(server) = open_key(root, &keys.server, view)? else {
        return Ok(false);
    };
    let mut kind = REG_VALUE_TYPE::default();
    let mut size = 0_u32;
    // SAFETY: an open key; no value name (the default value), no data
    // buffer, and writable locals for the type and the size.
    let status = unsafe {
        RegQueryValueExW(
            server.0,
            PCWSTR::null(),
            None,
            Some(&mut kind),
            None,
            Some(&mut size),
        )
    };
    match status {
        // More than the two bytes of a lone terminator: COM cannot load an
        // empty path.
        ERROR_SUCCESS => Ok((kind == REG_SZ || kind == REG_EXPAND_SZ) && size > 2),
        ERROR_FILE_NOT_FOUND => Ok(false),
        other => Err(other.0),
    }
}

/// What only the tests call: a reader's opens and read-only view, a mutex
/// to hold a name with, the descriptors read back, and a thread at a
/// lowered integrity level.
#[cfg(test)]
pub(super) mod testing {
    use std::marker::PhantomData;
    use std::sync::atomic::{Ordering, fence};

    use ::windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
    use ::windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSidToSidW,
        GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT,
    };
    use ::windows::Win32::Security::{
        CreateRestrictedToken, DACL_SECURITY_INFORMATION, DISABLE_MAX_PRIVILEGE, DuplicateTokenEx,
        EqualSid, GetLengthSid, LABEL_SECURITY_INFORMATION, OBJECT_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, RevertToSelf, SID_AND_ATTRIBUTES,
        SecurityAnonymous, SecurityImpersonation, SetTokenInformation, TOKEN_ADJUST_DEFAULT,
        TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER,
        TokenImpersonation, TokenIntegrityLevel, TokenUser,
    };
    use ::windows::Win32::System::Memory::{FILE_MAP_READ, MEMORY_BASIC_INFORMATION, VirtualQuery};
    use ::windows::Win32::System::Threading::{
        CreateMutexW, GetCurrentProcess, OpenEventW, OpenProcessToken,
        SYNCHRONIZATION_ACCESS_RIGHTS, SetThreadToken,
    };
    use ::windows::core::PWSTR;

    use super::{
        Descriptor, Handle, Mapping, SysError, code_of, effective_token, sid_text, terminated,
        token_information,
    };

    fn failed(error: &::windows::core::Error) -> SysError {
        SysError(code_of(error))
    }

    /// Opens the event `name` asking for `access`.
    pub(in crate::windows) fn open_event(name: &[u16], access: u32) -> Result<Handle, SysError> {
        let name = terminated(name)?;
        // SAFETY: a NUL-terminated name that outlives the call.
        unsafe { OpenEventW(SYNCHRONIZATION_ACCESS_RIGHTS(access), false, name) }
            .map(Handle)
            .map_err(|error| failed(&error))
    }

    /// A mutex named `name`, default descriptor.
    pub(in crate::windows) fn create_mutex(name: &[u16]) -> Result<Handle, SysError> {
        let name = terminated(name)?;
        // SAFETY: a NUL-terminated name that outlives the call.
        unsafe { CreateMutexW(None, false, name) }
            .map(Handle)
            .map_err(|error| failed(&error))
    }

    const READ_BACK: OBJECT_SECURITY_INFORMATION = OBJECT_SECURITY_INFORMATION(
        OWNER_SECURITY_INFORMATION.0 | DACL_SECURITY_INFORMATION.0 | LABEL_SECURITY_INFORMATION.0,
    );

    fn as_text(descriptor: PSECURITY_DESCRIPTOR) -> Result<String, SysError> {
        let mut text = PWSTR::null();
        // SAFETY: a valid descriptor and a writable local.
        unsafe {
            ConvertSecurityDescriptorToStringSecurityDescriptorW(
                descriptor,
                SDDL_REVISION_1,
                READ_BACK,
                &mut text,
                None,
            )
        }
        .map_err(|error| failed(&error))?;
        // SAFETY: a NUL-terminated string from the conversion, freed once
        // with `LocalFree` as it says.
        let string = unsafe {
            let string = text.to_string();
            let _ = LocalFree(Some(HLOCAL(text.0.cast())));
            string
        };
        string.map_err(|_| SysError(0))
    }

    /// The owner, DACL and label of the object behind `handle`, as SDDL.
    pub(in crate::windows) fn security_of(handle: &Handle) -> Result<String, SysError> {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: an open handle with `READ_CONTROL` (the creating handle has
        // full access) and a writable local; the descriptor is freed by the
        // `Descriptor` owner below.
        let code = unsafe {
            GetSecurityInfo(
                handle.0,
                SE_KERNEL_OBJECT,
                READ_BACK,
                None,
                None,
                None,
                None,
                Some(&mut descriptor),
            )
        };
        if code.0 != 0 {
            return Err(SysError(code.0));
        }
        as_text(Descriptor(descriptor).0)
    }

    /// The owner of the object behind `handle` (opened with `READ_CONTROL`)
    /// as a SID in the standard form, and whether it is this thread's user
    /// by `EqualSid`. By value, because the descriptor's SDDL text may name
    /// a well-known account by its alias (`LA` for the built-in
    /// Administrator, Microsoft, "SID Strings"), which the user's
    /// `S-1-5-21-…` text never equals.
    pub(in crate::windows) fn owner_of(handle: &Handle) -> Result<(String, bool), SysError> {
        let mut owner = PSID::default();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        // SAFETY: an open handle with `READ_CONTROL` and writable locals;
        // `owner` points into the descriptor, which the `Descriptor` owner
        // below frees after the last use of `owner`.
        let code = unsafe {
            GetSecurityInfo(
                handle.0,
                SE_KERNEL_OBJECT,
                OWNER_SECURITY_INFORMATION,
                Some(&mut owner),
                None,
                None,
                None,
                Some(&mut descriptor),
            )
        };
        if code.0 != 0 {
            return Err(SysError(code.0));
        }
        let descriptor = Descriptor(descriptor);
        let user = token_information(&effective_token()?, TokenUser)?;
        // SAFETY: the buffer holds a `TOKEN_USER` whose SID points into it;
        // both SIDs are alive for the calls.
        let (text, equal) = unsafe {
            let user = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
            (sid_text(owner)?, EqualSid(owner, user).is_ok())
        };
        drop(descriptor);
        Ok((text, equal))
    }

    /// `sddl` as the system writes it back, for comparing with
    /// [`security_of`].
    pub(in crate::windows) fn normalised(sddl: &str) -> Result<String, SysError> {
        let wide: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        as_text(Descriptor::from_sddl(&wide)?.0)
    }

    /// A section mapped read-only, as the filter maps `Frames`. Read with
    /// volatile reads behind full fences, weaker than atomics: an atomic
    /// access to a read-only page could fault (`core::sync::atomic`). The
    /// tests step the writer on the reader's own thread and never read
    /// while another thread of this process writes.
    #[derive(Debug)]
    pub(in crate::windows) struct ReadView(Mapping);

    /// Maps `len` bytes of `section` read-only.
    pub(in crate::windows) fn map_read(section: &Handle, len: u64) -> Result<ReadView, SysError> {
        Mapping::new(section, FILE_MAP_READ, len).map(ReadView)
    }

    impl ReadView {
        pub(in crate::windows) fn load_u32(&self, at: usize) -> Option<u32> {
            let word = self.0.range(at, 4)?.cast::<u32>();
            word.is_aligned().then_some(())?;
            fence(Ordering::SeqCst);
            // SAFETY: in bounds and aligned (checked); the view is mapped
            // for reading while `&self` lives; see the type's note on
            // concurrent writes.
            let value = unsafe { word.read_volatile() };
            fence(Ordering::SeqCst);
            Some(u32::from_le(value))
        }

        pub(in crate::windows) fn load_u64(&self, at: usize) -> Option<u64> {
            let word = self.0.range(at, 8)?.cast::<u64>();
            word.is_aligned().then_some(())?;
            fence(Ordering::SeqCst);
            // SAFETY: as in `load_u32`.
            let value = unsafe { word.read_volatile() };
            fence(Ordering::SeqCst);
            Some(u64::from_le(value))
        }

        /// Copies `out.len()` bytes from `at`; false past the view.
        pub(in crate::windows) fn copy_out(&self, at: usize, out: &mut [u8]) -> bool {
            let Some(from) = self.0.range(at, out.len()) else {
                return false;
            };
            fence(Ordering::SeqCst);
            // SAFETY: in bounds; `out` is private memory; see the type's
            // note on concurrent writes.
            unsafe { std::ptr::copy_nonoverlapping(from, out.as_mut_ptr(), out.len()) };
            fence(Ordering::SeqCst);
            true
        }

        /// The size of the region the view starts, from `VirtualQuery`.
        pub(in crate::windows) fn region_size(&self) -> usize {
            let mut info = MEMORY_BASIC_INFORMATION::default();
            // SAFETY: an address inside this process's mapped view and a
            // writable local of the size given.
            let written = unsafe {
                VirtualQuery(
                    Some(self.0.base.as_ptr().cast()),
                    &mut info,
                    size_of::<MEMORY_BASIC_INFORMATION>(),
                )
            };
            if written == 0 { 0 } else { info.RegionSize }
        }
    }

    /// The calling thread impersonating a duplicate of the process's token
    /// (see its constructors, `impersonate_at` and `impersonate_anonymous`);
    /// reverted when dropped, on the same thread. No privilege is needed:
    /// "the authenticated identity is same as the caller" (Microsoft,
    /// `ImpersonateLoggedOnUser`, which applies to all impersonate
    /// functions; "the calling thread does not need to have any particular
    /// privileges"), and a thread's token may be set to
    /// a level not higher than the process's (Microsoft, "Windows Integrity
    /// Mechanism Design": "The new integrity level cannot be higher than
    /// the integrity level in the primary access token of the process").
    pub(in crate::windows) struct Impersonating {
        _thread: PhantomData<*const ()>,
    }

    impl Drop for Impersonating {
        fn drop(&mut self) {
            // SAFETY: ends this thread's impersonation, which this thread
            // began (`Impersonating` is not `Send`).
            let _ = unsafe { RevertToSelf() };
        }
    }

    /// Makes this thread impersonate the process's token at integrity
    /// level `rid` (for example `0x1000` low, `0x2000` medium), with every
    /// privilege but `SeChangeNotifyPrivilege` disabled, as a user's
    /// process at that level has them: an elevated session may run with
    /// `SeTakeOwnershipPrivilege` enabled (an elevated SSH session does),
    /// which grants `WRITE_OWNER` on any object whatever its descriptor
    /// (Microsoft, privilege constants: "Required to take ownership of an
    /// object without being granted discretionary access"). In an elevated
    /// process the "medium" token is a lowered copy of the elevated one,
    /// still a member of Administrators with its privileges dropped: the
    /// unprivileged case for these descriptors, not a real medium logon's
    /// token.
    pub(in crate::windows) fn impersonate_at(rid: u32) -> Result<Impersonating, SysError> {
        let mut process = HANDLE::default();
        // SAFETY: a pseudo-handle and a writable local.
        unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY,
                &mut process,
            )
        }
        .map_err(|error| failed(&error))?;
        let process = Handle(process);
        let mut duplicate = HANDLE::default();
        let access = TOKEN_QUERY | TOKEN_IMPERSONATE | TOKEN_ADJUST_DEFAULT | TOKEN_DUPLICATE;
        // SAFETY: an open token handle and a writable local.
        unsafe {
            DuplicateTokenEx(
                process.0,
                access,
                None,
                SecurityImpersonation,
                TokenImpersonation,
                &mut duplicate,
            )
        }
        .map_err(|error| failed(&error))?;
        let duplicate = Handle(duplicate);
        let mut restricted = HANDLE::default();
        // SAFETY: an open token handle with `TOKEN_DUPLICATE` and a writable
        // local. `DISABLE_MAX_PRIVILEGE` makes the other lists ignored; the
        // new token is an impersonation token like `duplicate`, with the same
        // access, and has no restricting SIDs (Microsoft,
        // `CreateRestrictedToken`).
        unsafe {
            CreateRestrictedToken(
                duplicate.0,
                DISABLE_MAX_PRIVILEGE,
                None,
                None,
                None,
                &mut restricted,
            )
        }
        .map_err(|error| failed(&error))?;
        let restricted = Handle(restricted);
        lower(&restricted, rid)?;
        // SAFETY: an impersonation token with `TOKEN_IMPERSONATE`; the thread
        // keeps its own reference, so closing `restricted` after is sound.
        unsafe { SetThreadToken(None, Some(restricted.0)) }.map_err(|error| failed(&error))?;
        Ok(Impersonating {
            _thread: PhantomData,
        })
    }

    /// Makes this thread impersonate a duplicate of the process's token at
    /// the anonymous impersonation level, which `OpenThreadToken` refuses
    /// to open (`ERROR_CANT_OPEN_ANONYMOUS`): a thread whose token cannot
    /// be read. Reverted when dropped, on the same thread.
    pub(in crate::windows) fn impersonate_anonymous() -> Result<Impersonating, SysError> {
        let mut process = HANDLE::default();
        // SAFETY: a pseudo-handle and a writable local.
        unsafe {
            OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_DUPLICATE | TOKEN_QUERY,
                &mut process,
            )
        }
        .map_err(|error| failed(&error))?;
        let process = Handle(process);
        let mut duplicate = HANDLE::default();
        // SAFETY: an open token handle with `TOKEN_DUPLICATE` and a writable
        // local.
        unsafe {
            DuplicateTokenEx(
                process.0,
                TOKEN_QUERY | TOKEN_IMPERSONATE,
                None,
                SecurityAnonymous,
                TokenImpersonation,
                &mut duplicate,
            )
        }
        .map_err(|error| failed(&error))?;
        let duplicate = Handle(duplicate);
        // SAFETY: an impersonation token with `TOKEN_IMPERSONATE`; the thread
        // keeps its own reference, so closing `duplicate` after is sound.
        unsafe { SetThreadToken(None, Some(duplicate.0)) }.map_err(|error| failed(&error))?;
        Ok(Impersonating {
            _thread: PhantomData,
        })
    }

    fn lower(token: &Handle, rid: u32) -> Result<(), SysError> {
        let text: Vec<u16> = format!("S-1-16-{rid}").encode_utf16().chain([0]).collect();
        let mut sid = PSID::default();
        // SAFETY: a NUL-terminated SID string and a writable local; the SID
        // is freed below with `LocalFree`, as the call says.
        unsafe { ConvertStringSidToSidW(terminated(&text)?, &mut sid) }
            .map_err(|error| failed(&error))?;
        let label = TOKEN_MANDATORY_LABEL {
            Label: SID_AND_ATTRIBUTES {
                Sid: sid,
                Attributes: 0x20, // SE_GROUP_INTEGRITY
            },
        };
        // SAFETY: `label` and the SID it points to live across the call; the
        // length covers the structure and the SID, as Microsoft's
        // low-integrity sample passes it.
        let set = unsafe {
            let len = size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(sid);
            let set =
                SetTokenInformation(token.0, TokenIntegrityLevel, (&raw const label).cast(), len);
            let _ = LocalFree(Some(HLOCAL(sid.0)));
            set
        };
        set.map_err(|error| failed(&error))
    }

    /// Keys under `HKEY_CURRENT_USER\Software\Classes\CLSID` in one view,
    /// for the tests of the registration check.
    pub(in crate::windows) mod registry {
        use ::windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
        use ::windows::Win32::Security::DACL_SECURITY_INFORMATION;
        use ::windows::Win32::System::Registry::{
            HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, KEY_ALL_ACCESS, KEY_QUERY_VALUE,
            REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_VALUE_TYPE, RegCreateKeyExW,
            RegDeleteTreeW, RegOpenKeyExW, RegSetKeySecurity, RegSetValueExW,
        };
        use ::windows::core::PCWSTR;

        use super::super::{Descriptor, Key, SysError, View, terminated};

        /// `WRITE_DAC`, the one right `set_class_key_dacl` asks for.
        const WRITE_DAC: REG_SAM_FLAGS = REG_SAM_FLAGS(0x0004_0000);

        fn wide(text: &str) -> Vec<u16> {
            text.encode_utf16().chain([0]).collect()
        }

        fn checked(status: WIN32_ERROR) -> Result<(), SysError> {
            if status == ERROR_SUCCESS {
                Ok(())
            } else {
                Err(SysError(status.0))
            }
        }

        /// Creates `CLSID\{path}` under the user's classes in `view`, and
        /// sets its default value to `(type, bytes)` when one is given.
        pub(in crate::windows) fn create_class_key(
            view: View,
            path: &str,
            default: Option<(u32, &[u8])>,
        ) -> Result<(), SysError> {
            let path = wide(&format!("Software\\Classes\\CLSID\\{path}"));
            let mut key = HKEY::default();
            // SAFETY: a NUL-terminated path that outlives the call and a
            // writable local, owned by the `Key` below.
            checked(unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    terminated(&path)?,
                    None,
                    PCWSTR::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_ALL_ACCESS | view.flag(),
                    None,
                    &mut key,
                    None,
                )
            })?;
            let key = Key(key);
            let Some((kind, bytes)) = default else {
                return Ok(());
            };
            // SAFETY: an open key with `KEY_SET_VALUE`; the bytes outlive
            // the call.
            checked(unsafe {
                RegSetValueExW(
                    key.0,
                    PCWSTR::null(),
                    None,
                    REG_VALUE_TYPE(kind),
                    Some(bytes),
                )
            })
        }

        /// Opens `path` under `root` in `view`, asking for `access`: `None`
        /// when it is not there.
        fn open(
            root: HKEY,
            path: &str,
            view: View,
            access: REG_SAM_FLAGS,
        ) -> Result<Option<Key>, SysError> {
            let path = wide(path);
            let mut key = HKEY::default();
            // SAFETY: a NUL-terminated path and a writable local, owned by
            // the `Key` made from it.
            let status = unsafe {
                RegOpenKeyExW(
                    root,
                    terminated(&path)?,
                    None,
                    access | view.flag(),
                    &mut key,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(None);
            }
            checked(status)?;
            Ok(Some(Key(key)))
        }

        /// Sets the DACL of `CLSID\{path}` under the user's classes in
        /// `view` to the one `sddl` describes, through a handle opened for
        /// `WRITE_DAC` only.
        pub(in crate::windows) fn set_class_key_dacl(
            view: View,
            path: &str,
            sddl: &str,
        ) -> Result<(), SysError> {
            let full = format!("Software\\Classes\\CLSID\\{path}");
            let key = open(HKEY_CURRENT_USER, &full, view, WRITE_DAC)?
                .ok_or(SysError(ERROR_FILE_NOT_FOUND.0))?;
            let descriptor = Descriptor::from_sddl(&wide(sddl))?;
            // SAFETY: an open key with `WRITE_DAC` and a valid descriptor
            // that outlives the call.
            checked(unsafe { RegSetKeySecurity(key.0, DACL_SECURITY_INFORMATION, descriptor.0) })
        }

        /// Whether `CLSID\{name}` is under the user's classes in `view`.
        pub(in crate::windows) fn class_key_exists(
            view: View,
            name: &str,
        ) -> Result<bool, SysError> {
            let full = format!("Software\\Classes\\CLSID\\{name}");
            Ok(open(HKEY_CURRENT_USER, &full, view, KEY_QUERY_VALUE)?.is_some())
        }

        /// Whether `CLSID\{name}` is under `HKEY_CLASSES_ROOT` in `view`.
        pub(in crate::windows) fn classes_root_key_exists(
            view: View,
            name: &str,
        ) -> Result<bool, SysError> {
            let full = format!("CLSID\\{name}");
            Ok(open(HKEY_CLASSES_ROOT, &full, view, KEY_QUERY_VALUE)?.is_some())
        }

        /// Whether `name` is a class id in its registry form (braces
        /// around 8-4-4-4-12 hexadecimal digits): the only names
        /// `delete_class_tree` may be given, since an empty one would
        /// delete every class of the user's.
        pub(in crate::windows) fn deletable_name(name: &str) -> bool {
            name.len() == 38
                && name.bytes().enumerate().all(|(at, byte)| match at {
                    0 => byte == b'{',
                    37 => byte == b'}',
                    9 | 14 | 19 | 24 => byte == b'-',
                    _ => byte.is_ascii_hexdigit(),
                })
        }

        /// Removes `CLSID\{name}` and everything under it from the user's
        /// classes in `view`; nothing there is not an error. Panics unless
        /// `name` is a class id (`deletable_name`).
        pub(in crate::windows) fn delete_class_tree(
            view: View,
            name: &str,
        ) -> Result<(), SysError> {
            assert!(
                deletable_name(name),
                "delete_class_tree is given only class ids, not {name:?}"
            );
            let parent = wide("Software\\Classes\\CLSID");
            let mut key = HKEY::default();
            // SAFETY: a NUL-terminated path and a writable local, owned by
            // the `Key` below.
            let status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    terminated(&parent)?,
                    None,
                    KEY_ALL_ACCESS | view.flag(),
                    &mut key,
                )
            };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            checked(status)?;
            let key = Key(key);
            let name = wide(name);
            // SAFETY: an open key, opened in `view` with the access the
            // call needs, and a NUL-terminated subkey name.
            let status = unsafe { RegDeleteTreeW(key.0, terminated(&name)?) };
            if status == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            checked(status)
        }
    }
}

#[cfg(test)]
mod tests {
    use ::windows::Win32::System::Registry::HKEY_CLASSES_ROOT;

    use super::RegistryRoot;

    #[test]
    fn the_product_root_is_classes_root_with_no_prefix() {
        assert_eq!(
            RegistryRoot::ClassesRoot.key_and_prefix(),
            (HKEY_CLASSES_ROOT, "")
        );
    }
}
