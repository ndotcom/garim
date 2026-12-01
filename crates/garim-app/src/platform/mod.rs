// SPDX-License-Identifier: GPL-3.0-or-later
//! The per-system code of the tray app and window. Here: settling, at
//! start-up, the display and buses Garim's libraries may see (ADR-0010),
//! and the system's colour scheme.
//!
//! On Linux the decisions of [`crate::linux_env`] reach the libraries by
//! starting the program again, once, with a corrected environment: edition
//! 2024 makes changing the process environment `unsafe`, and the rules
//! allow that only for the ONNX Runtime switches. On other systems there
//! is nothing to settle.
//!
//! A program Garim starts later inherits the corrected environment: the
//! marker, and switched-off values such as `IBUS_ADDRESS=disabled:` and
//! `NO_AT_BRIDGE=1`. The task that first starts a child must give it its
//! own environment or start it through the portal.

use std::sync::OnceLock;

#[cfg(target_os = "linux")]
mod linux;

/// The system this build runs on, for what differs by system in the
/// window: its frame and some wording.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum System {
    /// macOS.
    Macos,
    /// Windows.
    Windows,
    /// Linux, and any other target.
    Linux,
}

/// This build's system. Any target that is not macOS or Windows gets
/// Linux's layout and wording.
///
/// A constant that callers pass on, not a query each layout or wording
/// function makes: every such function takes a [`System`], so all three
/// are tested on any host.
pub const SYSTEM: System = if cfg!(target_os = "macos") {
    System::Macos
} else if cfg!(target_os = "windows") {
    System::Windows
} else {
    System::Linux
};

/// What start-up found about the display and buses the app may use.
#[derive(Debug)]
pub enum StartEnvironment {
    /// The environment holds exactly what ADR-0010 lets the libraries see.
    Settled(Settled),
    /// Neither a local X display nor a Wayland display: no window can be
    /// shown. Nothing was started again.
    NoLocalDisplay,
    /// The environment could not be settled; the process must not go on
    /// to open a window or a bus.
    Failed(Failure),
}

/// Proof that the environment was settled, and what it holds, as kinds
/// only. Built only by this module.
///
/// Off Linux it is `x11` false and the other two true, meaning "nothing
/// was withheld", not "a bus exists".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settled {
    x11: bool,
    session_bus: bool,
    accessibility: bool,
}

impl Settled {
    /// Whether a local X display was passed on.
    pub fn x11(&self) -> bool {
        self.x11
    }

    /// Whether a session bus address was passed on; without one Garim
    /// has no tray, no portal client and no accessibility bridge.
    pub fn session_bus(&self) -> bool {
        self.session_bus
    }

    /// Whether an accessibility bus address was passed on. An inherited
    /// `NO_AT_BRIDGE=1` switches off only GTK's bridge, not accesskit's,
    /// so it does not make this false.
    pub fn accessibility(&self) -> bool {
        self.accessibility
    }

    /// A value for tests of code that receives one.
    #[cfg(test)]
    pub(crate) fn for_tests(x11: bool, session_bus: bool, accessibility: bool) -> Self {
        Settled {
            x11,
            session_bus,
            accessibility,
        }
    }
}

/// Why the environment could not be settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The program's own path could not be read, so it cannot be started
    /// again.
    NoExecutable,
    /// Starting the program again failed.
    Exec,
    /// The process was started again but does not hold the environment it
    /// was started with (the world changed in between, or the marker was
    /// forged).
    NotSettled,
}

/// Settles the environment and logs the outcome's kind once, never a
/// value.
///
/// Call it after `harden` and before anything that must happen once per
/// start: on Linux, when the environment has to be corrected, the calling
/// process image does not return from this call on success; the program
/// starts again from `main` with the corrected environment, and that image
/// returns. That image returns `Settled`, or `Failed(NotSettled)` when its
/// environment is not what was written. `NoLocalDisplay` starts nothing
/// again. The call may block for a few seconds while it asks the session
/// bus for the accessibility bus.
///
/// Every mode pays for it, since it runs before the arguments are read:
/// one more `execve`, and the query, which may start the accessibility bus
/// launcher by bus activation. A process started through the dynamic
/// loader directly (`ld.so garim-app`) cannot start again: `current_exe()`
/// then names the loader, which replaces the process without being given
/// the program and exits with its own error, so Garim does not start.
pub fn settle_start_environment() -> StartEnvironment {
    let outcome = settle();
    match &outcome {
        StartEnvironment::Settled(settled) => tracing::info!(
            x11 = settled.x11,
            session_bus = settled.session_bus,
            accessibility = settled.accessibility,
            "start environment settled"
        ),
        StartEnvironment::NoLocalDisplay => {
            tracing::warn!(kind = ?outcome, "start environment not usable");
        }
        StartEnvironment::Failed(kind) => tracing::warn!(?kind, "start environment not usable"),
    }
    outcome
}

#[cfg(target_os = "linux")]
fn settle() -> StartEnvironment {
    linux::settle(&linux::Real)
}

#[cfg(not(target_os = "linux"))]
fn settle() -> StartEnvironment {
    StartEnvironment::Settled(Settled {
        x11: false,
        session_bus: true,
        accessibility: true,
    })
}

/// The system's colour scheme preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme {
    /// The system prefers dark.
    Dark,
    /// The system prefers light, states no preference, or was not asked
    /// or did not answer.
    Light,
}

/// The system's colour scheme, asked once per process at the first call;
/// later calls return the same value without asking again (ADR-0010's
/// amendment of 2026-12-02 allows one portal read).
///
/// `Light` off Linux (winit reports the theme itself there, so the window
/// never uses this value), and on Linux without a session bus, on any
/// error, on a time-out, and for "no preference" or an unknown value. On
/// Linux the first call may block for up to five seconds and logs the
/// answer's kind once; call it before the window opens. Tests must not
/// call it: on a Linux desktop it would reach the real portal and fill
/// the process-wide cell.
pub fn system_theme(settled: &Settled) -> Scheme {
    static ASKED: OnceLock<Scheme> = OnceLock::new();
    *ASKED.get_or_init(|| ask(settled))
}

#[cfg(target_os = "linux")]
fn ask(settled: &Settled) -> Scheme {
    linux::system_theme(settled)
}

#[cfg(not(target_os = "linux"))]
fn ask(_: &Settled) -> Scheme {
    Scheme::Light
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_reports_what_it_was_built_with() {
        for (x11, session_bus, accessibility) in [(true, false, true), (false, true, false)] {
            let settled = Settled::for_tests(x11, session_bus, accessibility);
            assert_eq!(
                (
                    settled.x11(),
                    settled.session_bus(),
                    settled.accessibility()
                ),
                (x11, session_bus, accessibility)
            );
        }
    }
}
