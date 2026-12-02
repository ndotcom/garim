// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether Garim Camera's filter is registered, from what the two registry
//! views say (ADR-0021). A view counts when it has both keys of the
//! registration: the video input category's instance key for the camera's
//! CLSID, which is what applications list, and the class's
//! `InprocServer32` key with a non-empty string default value, which is
//! what COM loads. Nothing on disk is opened: a registration whose DLL was
//! deleted by hand reads as registered.
//!
//! Either view is enough: a 32-bit consumer reads the 32-bit view and a
//! native or emulated x64 one the 64-bit view (Microsoft, "Registry Keys
//! Affected by WOW64": `HKEY_LOCAL_MACHINE\SOFTWARE\Classes\CLSID` is
//! "Redirected"). Pure, so it is tested on every system; `sys` reads the
//! views.

/// What one registry view says of the camera's registration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ViewAnswer {
    /// A key or the server's string default value is not there, or the
    /// value is empty or not a string.
    Absent,
    /// Both keys are there and the server names a module.
    Present,
    /// A registry call failed otherwise, with its Win32 code.
    Failed(u32),
}

/// What the two views say together: the transport's check at a start and
/// the reader watch's on a scan that found a record both decide by it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Registered {
    /// At least one view has the registration.
    Yes,
    /// Neither view has it.
    No,
    /// No view has it and at least one could not be read: the Win32 code
    /// of the first that failed.
    Undecided(u32),
}

/// Registered when either view is present; not registered when both are
/// absent; undecided otherwise, since a view that could not be read may
/// hold the registration.
pub(crate) fn decide(native: ViewAnswer, wow: ViewAnswer) -> Registered {
    match (native, wow) {
        (ViewAnswer::Present, _) | (_, ViewAnswer::Present) => Registered::Yes,
        (ViewAnswer::Failed(code), _) | (_, ViewAnswer::Failed(code)) => {
            Registered::Undecided(code)
        }
        (ViewAnswer::Absent, ViewAnswer::Absent) => Registered::No,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCESS_DENIED: u32 = 5;
    const MORE_DATA: u32 = 234;

    #[test]
    fn registered_when_either_view_has_both_keys() {
        use ViewAnswer::{Absent, Present};
        assert_eq!(decide(Present, Absent), Registered::Yes);
        assert_eq!(decide(Absent, Present), Registered::Yes);
        assert_eq!(decide(Present, Present), Registered::Yes);
    }

    #[test]
    fn absent_when_no_view_has_the_keys() {
        assert_eq!(
            decide(ViewAnswer::Absent, ViewAnswer::Absent),
            Registered::No
        );
    }

    #[test]
    fn one_good_view_is_enough_when_the_other_failed() {
        use ViewAnswer::{Failed, Present};
        assert_eq!(decide(Present, Failed(ACCESS_DENIED)), Registered::Yes);
        assert_eq!(decide(Failed(ACCESS_DENIED), Present), Registered::Yes);
    }

    #[test]
    fn undecided_when_nothing_is_registered_and_a_view_failed() {
        use ViewAnswer::{Absent, Failed};
        assert_eq!(
            decide(Failed(ACCESS_DENIED), Absent),
            Registered::Undecided(ACCESS_DENIED)
        );
        assert_eq!(
            decide(Absent, Failed(ACCESS_DENIED)),
            Registered::Undecided(ACCESS_DENIED)
        );
        assert_eq!(
            decide(Failed(MORE_DATA), Failed(ACCESS_DENIED)),
            Registered::Undecided(MORE_DATA)
        );
    }
}
