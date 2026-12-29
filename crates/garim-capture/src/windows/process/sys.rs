// SPDX-License-Identifier: GPL-3.0-or-later
//! The system calls of the capture process on Windows (ADR-0032), and the
//! owning handle type: the only file of the process backend with `unsafe`.
//! Each block is one call, or one read the call above it made valid, with
//! its `// SAFETY:`.
//!
//! Every handle this file creates or duplicates is NOT inheritable: every
//! creating call passes no security attributes (so no inheritance) and the
//! duplication passes `bInheritHandle = FALSE`; the child is started with
//! inheritance off as well.

use std::ffi::{OsStr, c_void};
use std::io;
use std::iter::once;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use ::windows::Wdk::Foundation::{NtQueryObject, ObjectTypeInformation};
use ::windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use ::windows::Win32::System::Diagnostics::Debug::GetErrorMode;
use ::windows::Win32::System::ErrorReporting::WerGetFlags;
use ::windows::Win32::System::JobObjects::{
    CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
    SetInformationJobObject,
};
use ::windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_BASIC_INFORMATION,
    MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile, VirtualQuery,
};
use ::windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateEventW, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, INFINITE, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_JOB_LIST,
    PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS, PROCESS_DUP_HANDLE, PROCESS_INFORMATION,
    PROCESS_SYNCHRONIZE, STARTF_FORCEOFFFEEDBACK, STARTUPINFOEXW, SetEvent, TerminateProcess,
    UpdateProcThreadAttribute, WaitForMultipleObjects, WaitForSingleObject,
};
use ::windows::Win32::System::WindowsProgramming::PUBLIC_OBJECT_TYPE_INFORMATION;
use ::windows::core::{BOOL, PCWSTR, PWSTR};

/// The right to wait on a process.
pub(super) const SYNCHRONIZE: PROCESS_ACCESS_RIGHTS = PROCESS_SYNCHRONIZE;
/// The right to duplicate a process's handles (and so its full access:
/// held by the child for four calls only).
pub(super) const DUPLICATE_HANDLES: PROCESS_ACCESS_RIGHTS = PROCESS_DUP_HANDLE;

fn os(error: ::windows::core::Error) -> io::Error {
    io::Error::from_raw_os_error(error.code().0)
}

/// A kernel handle this process owns: closed exactly once, never
/// inheritable (see the module's doc).
pub(super) struct Owned(HANDLE);

// SAFETY: a kernel handle is a process-wide value that any thread may use;
// `Owned` closes it once, in `drop`, after every borrow has ended.
unsafe impl Send for Owned {}
// SAFETY: as above; the calls made through `&Owned` (wait, signal, query,
// map, duplicate) are safe to make from several threads at once.
unsafe impl Sync for Owned {}

impl Owned {
    fn new(handle: ::windows::core::Result<HANDLE>) -> io::Result<Owned> {
        let handle = handle.map_err(os)?;
        if handle.is_invalid() {
            return Err(io::Error::other("an invalid handle"));
        }
        Ok(Owned(handle))
    }

    /// The handle, for a call; still owned by `self`.
    pub(super) fn raw(&self) -> HANDLE {
        self.0
    }

    /// The handle's value, as the token carries it.
    pub(super) fn value(&self) -> u64 {
        self.0.0 as usize as u64
    }

    /// Whether the handle's inherit flag is set (`GetHandleInformation`).
    #[cfg(test)]
    pub(super) fn inheritable(&self) -> io::Result<bool> {
        use ::windows::Win32::Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT};
        let mut flags = 0_u32;
        // SAFETY: `self.0` is a handle this process owns; `flags` is a local
        // that outlives the call.
        unsafe { GetHandleInformation(self.0, &mut flags) }.map_err(os)?;
        Ok(flags & HANDLE_FLAG_INHERIT.0 != 0)
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by `self` and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// An unnamed section of `bytes` backed by the paging file, read-write,
/// default security, zero-filled by the system.
pub(super) fn section(bytes: usize) -> io::Result<Owned> {
    let bytes = u64::try_from(bytes).map_err(io::Error::other)?;
    // SAFETY: no file, no security attributes, no name: every pointer
    // argument is null.
    Owned::new(unsafe {
        CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            None,
            PAGE_READWRITE,
            (bytes >> 32) as u32,
            bytes as u32,
            PCWSTR::null(),
        )
    })
}

/// An unnamed auto-reset event, not signalled.
pub(super) fn event() -> io::Result<Owned> {
    // SAFETY: no security attributes and no name.
    Owned::new(unsafe { CreateEventW(None, false, false, PCWSTR::null()) })
}

/// An unnamed mutex: an object of another kind, for the kind check's test.
#[cfg(any(test, feature = "helper"))]
pub(super) fn mutex() -> io::Result<Owned> {
    use ::windows::Win32::System::Threading::CreateMutexW;
    // SAFETY: no security attributes and no name.
    Owned::new(unsafe { CreateMutexW(None, false, PCWSTR::null()) })
}

/// Sets `event`; false when the call failed.
pub(super) fn signal(event: &Owned) -> bool {
    // SAFETY: `event` is an owned event handle.
    unsafe { SetEvent(event.raw()) }.is_ok()
}

/// A mapped view of a section, read-write; unmapped when dropped.
pub(super) struct View {
    address: MEMORY_MAPPED_VIEW_ADDRESS,
    bytes: usize,
}

// SAFETY: the view is plain memory that both processes only ever read and
// write as atomics (`View::words`); its address is valid from any thread
// until `drop` unmaps it.
unsafe impl Send for View {}
// SAFETY: as above.
unsafe impl Sync for View {}

impl View {
    /// The view's first `bytes / 8` words (`bytes` as mapped).
    pub(super) fn words(&self) -> &[AtomicU64] {
        // SAFETY: the view is mapped read-write for `bytes` bytes from a
        // page-aligned (so 8-byte aligned) address until `self` is dropped,
        // which the borrow of `self` outlives; `AtomicU64` has no invalid
        // bit pattern, and the memory is only ever accessed as atomics,
        // in this process and in the peer.
        unsafe {
            std::slice::from_raw_parts(self.address.Value.cast::<AtomicU64>(), self.bytes / 8)
        }
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: the address is a view this value mapped and unmaps once.
        let _ = unsafe { UnmapViewOfFile(self.address) };
    }
}

/// Maps the first `bytes` of `section` read-write.
pub(super) fn map(section: &Owned, bytes: usize) -> io::Result<View> {
    // SAFETY: `section` is an owned section handle; the result is checked.
    let address =
        unsafe { MapViewOfFile(section.raw(), FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, bytes) };
    if address.Value.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(View { address, bytes })
}

/// The bytes the system mapped for `view` (its region's size, a whole
/// number of pages); 0 when the query fails.
pub(super) fn view_bytes(view: &View) -> usize {
    let mut information = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: the address is a live view; `information` is a local of the
    // size passed, which outlives the call.
    let written = unsafe {
        VirtualQuery(
            Some(view.address.Value.cast_const()),
            &mut information,
            size_of::<MEMORY_BASIC_INFORMATION>(),
        )
    };
    if written == 0 {
        0
    } else {
        information.RegionSize
    }
}

/// How a [`wait_any`] ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Signalled {
    /// The handle at this index was signalled (the first, if several).
    Index(usize),
    /// None within the timeout.
    TimedOut,
    /// The wait failed.
    Failed,
}

/// Waits for the first of `handles` (at most four here) for `timeout`;
/// `Duration::MAX` waits without a bound. Rounds a timeout up to whole
/// milliseconds, so a short one never becomes a busy loop.
pub(super) fn wait_any(handles: &[HANDLE], timeout: Duration) -> Signalled {
    let millis = if timeout == Duration::MAX {
        INFINITE
    } else {
        u32::try_from(timeout.as_nanos().div_ceil(1_000_000))
            .map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1))
    };
    // SAFETY: every handle in the slice is owned by a caller's `Owned` for
    // the length of the call.
    let event = unsafe { WaitForMultipleObjects(handles, false, millis) };
    if event == WAIT_TIMEOUT {
        return Signalled::TimedOut;
    }
    if event == WAIT_FAILED {
        return Signalled::Failed;
    }
    match event.0.checked_sub(WAIT_OBJECT_0.0).map(|at| at as usize) {
        Some(at) if at < handles.len() => Signalled::Index(at),
        // An abandoned mutex or anything else: not one of ours.
        _ => Signalled::Failed,
    }
}

/// A new job whose processes are killed when its last handle closes.
pub(super) fn job_kill_on_close() -> io::Result<Owned> {
    // SAFETY: no security attributes and no name.
    let job = Owned::new(unsafe { CreateJobObjectW(None, PCWSTR::null()) })?;
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: `limits` is a local of the size passed, which outlives the
    // call; `job` is owned.
    unsafe {
        SetInformationJobObject(
            job.raw(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast::<c_void>(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    }
    .map_err(os)?;
    Ok(job)
}

/// Whether `process` is in `job` (true also once it has exited).
pub(super) fn in_job(process: &Owned, job: &Owned) -> io::Result<bool> {
    let mut result = BOOL::default();
    // SAFETY: both handles are owned; `result` is a local that outlives
    // the call.
    unsafe { IsProcessInJob(process.raw(), Some(job.raw()), &mut result) }.map_err(os)?;
    Ok(result.as_bool())
}

/// Deletes the attribute list when dropped (declared after what the list
/// points at, so it is dropped before it).
struct AttributeList(LPPROC_THREAD_ATTRIBUTE_LIST);

impl Drop for AttributeList {
    fn drop(&mut self) {
        // SAFETY: the list was initialised and its buffer and values are
        // still alive (see `start_in_job`).
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

/// Starts `exe` with `command_line`, inheriting no handle, with the host's
/// environment and directory, inside `job` from its first instruction
/// (the job list attribute), with no busy cursor; closes the thread
/// handle and returns the process's.
pub(super) fn start_in_job(exe: &OsStr, command_line: &OsStr, job: &Owned) -> io::Result<Owned> {
    start_with(exe, command_line, job, PROCESS_CREATION_FLAGS(0))
}

/// [`start_in_job`] with the process's first thread suspended (the
/// helper's look at a terminate of a process that has run nothing).
#[cfg(feature = "helper")]
pub(super) fn start_suspended_in_job(
    exe: &OsStr,
    command_line: &OsStr,
    job: &Owned,
) -> io::Result<Owned> {
    use ::windows::Win32::System::Threading::CREATE_SUSPENDED;
    start_with(exe, command_line, job, CREATE_SUSPENDED)
}

fn start_with(
    exe: &OsStr,
    command_line: &OsStr,
    job: &Owned,
    more: PROCESS_CREATION_FLAGS,
) -> io::Result<Owned> {
    let exe: Vec<u16> = exe.encode_wide().chain(once(0)).collect();
    let mut line: Vec<u16> = command_line.encode_wide().chain(once(0)).collect();
    // Microsoft: the attribute's value "must persist until the attribute
    // list is destroyed": the array and the buffer are declared before the
    // list's guard, so they are dropped after it.
    let jobs = [job.raw()];
    let mut size = 0_usize;
    // SAFETY: the sizing call: no list, `size` a local; it fails as
    // documented and fills `size`.
    let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut size) };
    let mut buffer = vec![0_u64; size.div_ceil(8).max(1)];
    let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast::<c_void>());
    // SAFETY: `buffer` holds at least `size` bytes, 8-byte aligned, and
    // outlives the list.
    unsafe { InitializeProcThreadAttributeList(Some(list), 1, None, &mut size) }.map_err(os)?;
    let guard = AttributeList(list);
    // SAFETY: the list is initialised; `jobs` outlives it (above).
    unsafe {
        UpdateProcThreadAttribute(
            guard.0,
            0,
            PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
            Some(jobs.as_ptr().cast::<c_void>()),
            size_of_val(&jobs),
            None,
            None,
        )
    }
    .map_err(os)?;
    let mut startup = STARTUPINFOEXW::default();
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_FORCEOFFFEEDBACK;
    startup.lpAttributeList = guard.0;
    let mut started = PROCESS_INFORMATION::default();
    // SAFETY: `exe` and `line` are NUL-terminated locals (`line` writable,
    // as the call requires); no inheritance; `startup` and `started` are
    // locals of their types; the list is alive.
    unsafe {
        CreateProcessW(
            PCWSTR(exe.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | more,
            None,
            PCWSTR::null(),
            &startup.StartupInfo,
            &mut started,
        )
    }
    .map_err(os)?;
    drop(Owned(started.hThread));
    drop(guard);
    Ok(Owned(started.hProcess))
}

/// Opens process `pid` with `access`, not inheritable.
pub(super) fn open_process(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> io::Result<Owned> {
    // SAFETY: plain values; the result is checked.
    Owned::new(unsafe { OpenProcess(access, false, pid) })
}

/// Duplicates the handle `value` of `host` into this process, with the
/// same access, not inheritable.
pub(super) fn take_from(host: &Owned, value: u64) -> io::Result<Owned> {
    let value = usize::try_from(value).map_err(io::Error::other)?;
    let mut taken = HANDLE::default();
    // SAFETY: `host` is an owned process handle with the right to
    // duplicate; the source value is only interpreted inside `host`;
    // `taken` is a local that outlives the call.
    unsafe {
        DuplicateHandle(
            host.raw(),
            HANDLE(value as *mut c_void),
            GetCurrentProcess(),
            &mut taken,
            0,
            false,
            DUPLICATE_SAME_ACCESS,
        )
    }
    .map_err(os)?;
    Owned::new(Ok(taken))
}

/// The kinds of kernel object the child checks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    /// A section (a file mapping).
    Section,
    /// An event.
    Event,
    /// Anything else.
    Other,
}

/// The kind of the object `handle` names, by its type name
/// (`NtQueryObject` with `ObjectTypeInformation`, as Chromium's
/// `GetObjectTypeName`, `base/win/win_util.cc` L1221-1254 at e63d6632).
pub(super) fn kind_of(handle: &Owned) -> io::Result<Kind> {
    // Room for the structure and the name the system writes after it.
    let mut buffer = [0_u64; 128];
    let mut returned = 0_u32;
    // SAFETY: `buffer` is a local of the length passed, 8-byte aligned,
    // which outlives the call; `handle` is owned.
    let status = unsafe {
        NtQueryObject(
            Some(handle.raw()),
            ObjectTypeInformation,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            size_of_val(&buffer) as u32,
            Some(&mut returned),
        )
    };
    if status.0 < 0 {
        return Err(io::Error::other("the object's type could not be read"));
    }
    // SAFETY: the call succeeded and wrote the structure at the buffer's
    // start; the buffer is larger than it and aligned for it.
    let information = unsafe {
        buffer
            .as_ptr()
            .cast::<PUBLIC_OBJECT_TYPE_INFORMATION>()
            .read()
    };
    let name = information.TypeName;
    let units = usize::from(name.Length / 2);
    let start = buffer.as_ptr() as usize;
    let end = start + size_of_val(&buffer);
    let at = name.Buffer.0 as usize;
    if name.Buffer.is_null() || !at.is_multiple_of(2) || at < start || at + units * 2 > end {
        return Err(io::Error::other(
            "the object's type name lies outside its buffer",
        ));
    }
    // SAFETY: the name's `units` UTF-16 units lie inside `buffer` (checked
    // above), which the system wrote and which outlives this slice.
    let name = unsafe { std::slice::from_raw_parts(name.Buffer.0.cast_const(), units) };
    let is = |expected: &str| expected.encode_utf16().eq(name.iter().copied());
    Ok(if is("Section") {
        Kind::Section
    } else if is("Event") {
        Kind::Event
    } else {
        Kind::Other
    })
}

/// Whether `process` has exited; a failed wait reads as "not exited".
pub(super) fn exited(process: &Owned) -> bool {
    // SAFETY: `process` is an owned process handle.
    let event = unsafe { WaitForSingleObject(process.raw(), 0) };
    event == WAIT_OBJECT_0
}

/// Terminates `process` with `code`; an error (it has exited) is ignored.
pub(super) fn terminate(process: &Owned, code: u32) {
    // SAFETY: `process` is an owned process handle.
    let _ = unsafe { TerminateProcess(process.raw(), code) };
}

/// The process's exit code, once it has exited (`None` while it runs or
/// when the call fails).
#[cfg(any(test, feature = "helper"))]
pub(super) fn exit_code(process: &Owned) -> Option<u32> {
    use ::windows::Win32::System::Threading::GetExitCodeProcess;
    if !exited(process) {
        return None;
    }
    let mut code = 0_u32;
    // SAFETY: `process` is owned; `code` is a local that outlives the call.
    unsafe { GetExitCodeProcess(process.raw(), &mut code) }.ok()?;
    Some(code)
}

/// Ends this process with `code`: no library detach, no error report, no
/// tidy close of a thread that may be inside Media Foundation (Microsoft's
/// `ExitProcess` page; Firefox's `AppShutdown::DoImmediateExit`). The call
/// does not return when a process ends itself (Microsoft's
/// `TerminateProcess` page); were it ever to, the thread parks for good
/// instead of taking a second exit path.
pub(super) fn end_this_process(code: u8) -> ! {
    // The process's end is the camera's release here (`clippy.toml` bans
    // `std::process::exit` so that a tidy release runs; in the capture
    // process the tidy release is the very thing that may hang).
    // SAFETY: the pseudo-handle of this process; no argument is a pointer.
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), u32::from(code)) };
    loop {
        // SAFETY: the pseudo-handle of this process, which never becomes
        // invalid; it is signalled only when the process has ended.
        let _ = unsafe { WaitForSingleObject(GetCurrentProcess(), INFINITE) };
    }
}

/// This process's error mode (`GetErrorMode`).
pub(super) fn error_mode() -> u32 {
    // SAFETY: no arguments.
    unsafe { GetErrorMode() }
}

/// This process's fault-reporting flags (`WerGetFlags`).
pub(super) fn fault_flags() -> io::Result<u32> {
    // SAFETY: the pseudo-handle of this process.
    unsafe { WerGetFlags(GetCurrentProcess()) }
        .map(|flags| flags.0)
        .map_err(os)
}

/// The rights to wait on a process and read its exit code (the helper's
/// look at a child it did not start).
#[cfg(feature = "helper")]
pub(super) const WATCH_AND_QUERY: PROCESS_ACCESS_RIGHTS = PROCESS_ACCESS_RIGHTS(
    PROCESS_SYNCHRONIZE.0
        | ::windows::Win32::System::Threading::PROCESS_QUERY_LIMITED_INFORMATION.0,
);

/// [`WATCH_AND_QUERY`] and the right to terminate (the helper's own
/// terminate of a child, with a code no other path uses).
#[cfg(feature = "helper")]
pub(super) const WATCH_QUERY_AND_TERMINATE: PROCESS_ACCESS_RIGHTS = PROCESS_ACCESS_RIGHTS(
    WATCH_AND_QUERY.0 | ::windows::Win32::System::Threading::PROCESS_TERMINATE.0,
);

/// Sets this process's error mode to `mode` and, when `flags` is given,
/// its fault-reporting flags: what `garim-app`'s `harden` does at start,
/// for the helper's child roles, which do not run `garim-app`'s `main`.
#[cfg(feature = "helper")]
pub(super) fn set_hardening(mode: u32, flags: Option<u32>) -> io::Result<()> {
    use ::windows::Win32::System::Diagnostics::Debug::{SetErrorMode, THREAD_ERROR_MODE};
    use ::windows::Win32::System::ErrorReporting::{WER_FAULT_REPORTING, WerSetFlags};
    // SAFETY: a plain value; the previous mode it returns is not needed.
    let _ = unsafe { SetErrorMode(THREAD_ERROR_MODE(mode)) };
    if let Some(flags) = flags {
        // SAFETY: a plain value.
        unsafe { WerSetFlags(WER_FAULT_REPORTING(flags)) }.map_err(os)?;
    }
    Ok(())
}

/// The id of `process`; 0 when the call fails.
#[cfg(feature = "helper")]
pub(super) fn process_id(process: &Owned) -> u32 {
    use ::windows::Win32::System::Threading::GetProcessId;
    // SAFETY: `process` is an owned process handle.
    unsafe { GetProcessId(process.raw()) }
}

/// Sets the inherit flag of `handle` (a handle of the standard library's,
/// for the helper's check that a child inherits nothing).
#[cfg(feature = "helper")]
pub(super) fn make_inheritable(handle: std::os::windows::io::RawHandle) -> io::Result<()> {
    use ::windows::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    // SAFETY: `handle` is a live handle the caller owns for the call.
    unsafe { SetHandleInformation(HANDLE(handle), HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }
        .map_err(os)
}

/// Puts this process into a new job whose processes may not use handles
/// of user objects of processes outside it (`JOB_OBJECT_UILIMIT_HANDLES`):
/// the outer job some launchers start programs in.
#[cfg(feature = "helper")]
pub(super) fn enter_a_ui_limited_job() -> io::Result<Owned> {
    use ::windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, JOB_OBJECT_UILIMIT_HANDLES, JOBOBJECT_BASIC_UI_RESTRICTIONS,
        JobObjectBasicUIRestrictions,
    };
    // SAFETY: no security attributes and no name.
    let job = Owned::new(unsafe { CreateJobObjectW(None, PCWSTR::null()) })?;
    let limits = JOBOBJECT_BASIC_UI_RESTRICTIONS {
        UIRestrictionsClass: JOB_OBJECT_UILIMIT_HANDLES,
    };
    // SAFETY: `limits` is a local of the size passed, which outlives the
    // call; `job` is owned.
    unsafe {
        SetInformationJobObject(
            job.raw(),
            JobObjectBasicUIRestrictions,
            (&raw const limits).cast::<c_void>(),
            size_of::<JOBOBJECT_BASIC_UI_RESTRICTIONS>() as u32,
        )
    }
    .map_err(os)?;
    // SAFETY: `job` is owned; the pseudo-handle of this process.
    unsafe { AssignProcessToJobObject(job.raw(), GetCurrentProcess()) }.map_err(os)?;
    Ok(job)
}
