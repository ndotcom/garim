// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows address opener: one `ShellExecuteW` with the "open" verb,
//! between `CoInitializeEx` and `CoUninitialize`, on a short-lived thread
//! of its own for each address (`.claude/rules/rust.md`, the fifth
//! `unsafe` exception).
//!
//! A thread per call, because the shell's call can block for an unbounded
//! time inside the system (Electron's `shell/common/platform_util_win.cc`
//! gives that reason for running it off the UI thread); a call that never
//! returns parks one thread, and later clicks still act. The thread is
//! detached: at quit a call still in the shell ends with the process.

use std::iter;

use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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

#[cfg(test)]
mod tests {
    use super::*;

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
