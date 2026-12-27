// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether this process's login session is the console's (ADR-0012
//! item 2): one post starts every logged-in user's launch agent, and only
//! the console's start goes on. The read asks the window server, so it is
//! kept apart from the start request (`start_request.rs`), which runs
//! before the one-instance lock.

use std::ptr::NonNull;

use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CFType};

use crate::start::Console;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    /// `CGSession.h`: the current session's dictionary, owned by the caller
    /// (the Copy rule), or null outside a graphical session.
    fn CGSessionCopyCurrentDictionary() -> *const CFDictionary<CFString, CFType>;
}

/// `kCGSessionOnConsoleKey` is a `CFSTR` macro in `CGSession.h`, not a
/// symbol, so its text is spelled here.
pub(super) const ON_CONSOLE_KEY: &str = "kCGSSessionOnConsoleKey";

/// See [`crate::start::console_session`].
pub(crate) fn console_session() -> Console {
    // SAFETY: takes no arguments and may be called from any thread; the
    // result is null or a dictionary this process owns.
    let raw = unsafe { CGSessionCopyCurrentDictionary() };
    let Some(raw) = NonNull::new(raw.cast_mut()) else {
        return console_answer(None);
    };
    // SAFETY: a Copy function's non-null result carries one reference that
    // is ours; `CFRetained` releases it exactly once when dropped.
    let session: CFRetained<CFDictionary<CFString, CFType>> = unsafe { CFRetained::from_raw(raw) };
    let on_console = session
        .get(&CFString::from_static_str(ON_CONSOLE_KEY))
        .and_then(|value| value.downcast::<CFBoolean>().ok())
        .map(|value| value.value());
    console_answer(Some(on_console))
}

/// `reading`: `None` with no dictionary; `Some(None)` with no such key, or
/// one that is not a boolean.
pub(super) fn console_answer(reading: Option<Option<bool>>) -> Console {
    match reading {
        Some(Some(true)) => Console::Yes,
        Some(Some(false)) => Console::No,
        Some(None) | None => Console::Unknown,
    }
}
