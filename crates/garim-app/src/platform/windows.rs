// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows address opener: one `ShellExecuteW` with the "open" verb,
//! between `CoInitializeEx` and `CoUninitialize`, on a short-lived thread
//! of its own for each address (`.claude/rules/rust.md`, the fifth
//! `unsafe` exception); and the message box that says the window could not
//! be opened, shown only on a visible window station (the sixth).
//!
//! A thread per call, because the shell's call can block for an unbounded
//! time inside the system (Electron's `shell/common/platform_util_win.cc`
//! gives that reason for running it off the UI thread); a call that never
//! returns parks one thread, and later clicks still act. The thread is
//! detached: at quit a call still in the shell ends with the process.

use std::iter;
use std::ptr::null_mut;

use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TASKMODAL, MessageBoxW, SW_SHOWNORMAL, WSF_VISIBLE,
};

use super::{Address, log_failure};

/// The verb "open", NUL-terminated UTF-16.
const OPEN: [u16; 5] = [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0];

/// Starts the thread that opens `address`; a thread that cannot be
/// started is the one failure logged here.
pub(super) fn open(address: Address) {
    let spawned = std::thread::Builder::new()
        .name("garim-open".into())
        .spawn(move || run(address));
    if spawned.is_err() {
        log_failure(address, None);
    }
}

/// `text` as UTF-16 with one NUL at its end, as the wide calls take it.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(iter::once(0)).collect()
}

/// The opener thread's body.
fn run(address: Address) {
    let file = wide(address.text());
    let flags = (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32;
    // SAFETY: the reserved pointer is null as documented and the flags are
    // a plain integer; the matching `CoUninitialize` below runs on this
    // same thread, which nothing else uses.
    let initialised = unsafe { CoInitializeEx(std::ptr::null(), flags) };
    if initialised < 0 {
        log_failure(address, Some(i64::from(initialised)));
        return;
    }
    // SAFETY: `OPEN` is static and `file` is a local, both NUL-terminated,
    // and both outlive the call, which only reads them; every optional
    // pointer (window, parameters, directory) is null.
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            OPEN.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    // The result is a code, not a handle: 32 and below are errors.
    let code = result as isize;
    if code <= 32 {
        log_failure(address, Some(code as i64));
    }
    // SAFETY: pairs the successful `CoInitializeEx` above on this thread.
    unsafe { CoUninitialize() };
}

/// Shows the message box that says the window could not be opened, when
/// this process's window station is visible; returns when it is closed.
/// Its result is ignored: when the box cannot be shown nothing more can be
/// done, and the log line was already written.
///
/// The flags are those Alacritty's fatal-error box uses: an error icon and
/// one OK button, brought to the front, and task-modal, which Microsoft
/// advises when the caller has no window handle, as here.
pub(super) fn tell_window_failed(title: &str, text: &str) {
    if !station_is_visible(station_flags()) {
        return;
    }
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both buffers are locals, NUL-terminated, and outlive the
    // call, which only reads them; there is no owner window (null).
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND | MB_TASKMODAL,
        )
    };
}

/// `WSF_VISIBLE` in the type of the flags it is tested against: windows-sys
/// declares the bit an `i32` and `USEROBJECTFLAGS::dwFlags` a `u32`.
const VISIBLE: u32 = WSF_VISIBLE as u32;

/// The flags of this process's window station, or `None` when they cannot
/// be read.
fn station_flags() -> Option<u32> {
    // SAFETY: the call takes no arguments. The handle is the process's own
    // and is not closed here (Microsoft documents that it must not be).
    let station = unsafe { GetProcessWindowStation() };
    if station.is_null() {
        return None;
    }
    let mut flags = USEROBJECTFLAGS::default();
    // SAFETY: `station` is the live handle above; `flags` is a local of
    // exactly the size passed and outlives the call; the optional length
    // pointer is null.
    let read = unsafe {
        GetUserObjectInformationW(
            station,
            UOI_FLAGS,
            (&raw mut flags).cast(),
            size_of::<USEROBJECTFLAGS>() as u32,
            null_mut(),
        )
    };
    (read != 0).then_some(flags.dwFlags)
}

/// Whether a window station with `flags` shows anything to anybody. Flags
/// that could not be read count as not visible: a box nobody can close is
/// worse than no box (Zed decides so; .NET assumes the opposite).
fn station_is_visible(flags: Option<u32>) -> bool {
    flags.is_some_and(|flags| (flags & VISIBLE) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure: no test calls the window-station query or the message box.
    #[test]
    fn a_station_is_visible_only_with_its_flag_set() {
        assert!(!station_is_visible(None));
        assert!(!station_is_visible(Some(0)));
        assert!(station_is_visible(Some(VISIBLE)));
        assert!(station_is_visible(Some(VISIBLE | 0b110)));
        assert!(!station_is_visible(Some(0b110)));
        assert!(!station_is_visible(Some(u32::MAX & !VISIBLE)));
    }

    #[test]
    fn the_wide_address_ends_in_one_nul_and_round_trips() {
        for address in [Address::Homepage, Address::Email] {
            let text = address.text();
            let built = wide(text);
            assert_eq!(built.last(), Some(&0), "{text}");
            assert_eq!(built.iter().filter(|unit| **unit == 0).count(), 1, "{text}");
            let back = String::from_utf16(&built[..built.len() - 1]);
            assert_eq!(back.ok().as_deref(), Some(text));
        }
        assert_eq!(String::from_utf16(&OPEN[..4]).ok().as_deref(), Some("open"));
    }
}
