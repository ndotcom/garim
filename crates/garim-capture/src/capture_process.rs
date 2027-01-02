// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's entry (ADR-0032): how a start of Garim's own
//! executable is recognised as a capture process, and the call that
//! becomes it. A capture start is never an application instance.

use std::ffi::OsStr;

/// What the host writes before the token, as the child's one argument.
pub const ARGUMENT: &str = "--capture-process=";

/// Whether this start is a capture process: `Some(token)` when the FIRST
/// argument begins with [`ARGUMENT`]. The token is what follows it when
/// that is UTF-8 and no further argument exists (`more` false); otherwise
/// the empty token, which every backend refuses. `None`: an ordinary start.
/// No other argument position, spelling or environment variable starts a
/// capture process.
pub fn requested(first: Option<&OsStr>, more: bool) -> Option<&str> {
    // An `OsStr`'s encoded bytes are a superset of UTF-8 on every system,
    // so a byte prefix match of an ASCII prefix is exact.
    let tail = first?
        .as_encoded_bytes()
        .strip_prefix(ARGUMENT.as_bytes())?;
    Some(if more {
        ""
    } else {
        std::str::from_utf8(tail).unwrap_or("")
    })
}

/// What the starting code did to this very process before [`enter`]: its
/// start-up hardening (ADR-0018), as the capture process checks it
/// (ADR-0032).
#[derive(Clone, Copy, Debug)]
pub struct Hardening {
    /// Whether no step of the hardening failed.
    pub all_done: bool,
    /// The address of the handler the hardening installed for the fatal
    /// signals, which the child checks every one of them carries (macOS);
    /// `None` where the system has no such step, or it was not done.
    pub fatal_signal_handler: Option<usize>,
}

/// Becomes the capture process and never returns: the system's child with
/// `token`, told what this process's own hardening did. Where the system
/// has no capture process (every system but Windows and macOS) the process
/// exits with 2, as a refused child does. To be called on the main thread,
/// directly after the hardening and before anything of the application (a
/// window, the instance lock, settings, the log, a console). On macOS the
/// child refuses (2) unless `hardening` says every step was done and this
/// process carries exactly the handler it names.
pub fn enter(token: &str, hardening: Hardening) -> ! {
    crate::system_enter(token, hardening)
}

#[cfg(test)]
mod tests {
    use std::ffi::{OsStr, OsString};

    use super::requested;

    #[test]
    fn capture_process_is_requested_only_by_the_first_argument_with_its_exact_prefix() {
        let cases: [(Option<&str>, bool, Option<&str>); 9] = [
            (Some("--capture-process=abc"), false, Some("abc")),
            (Some("--capture-process=abc"), true, Some("")),
            (Some("--capture-process="), false, Some("")),
            (Some("--capture-process="), true, Some("")),
            (Some("--capture-process"), false, None),
            (Some("--Capture-Process=x"), false, None),
            (Some(" --capture-process=x"), false, None),
            (Some("x"), false, None),
            (None, false, None),
        ];
        for (first, more, expected) in cases {
            let got = requested(first.map(OsStr::new), more);
            assert_eq!(got, expected, "{first:?}, more: {more}");
        }
    }

    /// A tail that is not UTF-8 is the empty token, which every backend
    /// refuses.
    #[test]
    fn capture_process_with_a_tail_that_is_not_utf8_is_the_empty_token() {
        let first = not_utf8_tail();
        assert_eq!(requested(Some(&first), false), Some(""));
        assert_eq!(requested(Some(&first), true), Some(""));
    }

    #[cfg(unix)]
    fn not_utf8_tail() -> OsString {
        use std::os::unix::ffi::OsStringExt;
        let mut bytes = super::ARGUMENT.as_bytes().to_vec();
        bytes.extend([b'a', 0xff, b'b']);
        OsString::from_vec(bytes)
    }

    #[cfg(windows)]
    fn not_utf8_tail() -> OsString {
        use std::os::windows::ffi::OsStringExt;
        // A lone surrogate: not UTF-8 once encoded.
        let mut wide: Vec<u16> = super::ARGUMENT.encode_utf16().collect();
        wide.extend([u16::from(b'a'), 0xD800, u16::from(b'b')]);
        OsString::from_wide(&wide)
    }
}
