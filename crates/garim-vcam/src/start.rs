// SPDX-License-Identifier: GPL-3.0-or-later
//! How a camera reader starts the host (ADR-0012 item 2): the one argument
//! a host started that way receives, spelled once for every system; on
//! macOS the notification that starts it, the start request it must take,
//! and the read of whether its session is the console's.

/// The argument a host is started with when a camera reader started it
/// (ADR-0012 item 2), alone. On macOS the host bundle's launch agent
/// passes it (its property list's `ProgramArguments`); the Windows filter
/// passes exactly this as the only argument after the quoted path (the
/// generated transport header gives it to the filter as
/// `GARIM_STARTED_BY_CAMERA_ARGUMENT`). A host started with it takes the
/// start request ([`take_launch_event`]), then the one-instance lock (when
/// another instance runs it ends with one log line; when the lock cannot be
/// tried, with an error and failure), then ends when its session is not the
/// console's ([`console_session`]). On macOS it then runs with its window
/// hidden, ending itself after 30 s in which the window stays hidden, no
/// loop runs and no reader the keeper would start a loop for is counted;
/// opening the window makes it an ordinary run. On every other system
/// (`garim-app`'s `platform::camera_start_has_host`), and wherever no
/// window can be shown, it ends there with one log line and no window.
/// Whether an installer may register the host for such starts is
/// ADR-0019's list of conditions.
pub const STARTED_BY_CAMERA_ARGUMENT: &str = "--started-by-camera";

/// The name of the Darwin notification Garim Camera's extension posts when
/// its reader count leaves zero; it carries nothing else. The host
/// bundle's launch agent is started by it (ADR-0012 item 2). The extension
/// (`StartSignal.swift`), the agent's property list and the bundle check
/// hold the same string; contract tests hold them equal.
pub const CAMERA_READER_STARTED_NOTIFICATION: &str = "me.netwalk.garim.camera-reader-started";

/// The file name of the start agent's property list on macOS: the one
/// entry of the host bundle's `Contents/Library/LaunchAgents`, and the
/// name by which the host registers that agent with the system
/// (`SMAppService.agent`; ADR-0012 item 6 and its amendment of
/// 2026-12-27, piece E). The agent is the one started by
/// [`CAMERA_READER_STARTED_NOTIFICATION`]. The committed list
/// (`platform/macos/HostApp`) and the bundle check (`check-bundle.sh`'s
/// `AGENT_FILE`) hold the same name; a contract test holds them equal. A
/// bundle that holds the list under another name is refused by the bundle
/// check.
pub const CAMERA_START_AGENT_LIST: &str = "me.netwalk.garim.camera-start.plist";

/// What became of the start request a host started for a camera reader
/// was given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchEvent {
    /// The system handed this process its start request and it is taken:
    /// the system will not start this job again for it.
    Taken,
    /// No request arrived within the bound: this process was not started by
    /// the system for a reader (started by hand with the argument, or on a
    /// system with no such events), or this process asked before.
    None,
}

/// Takes the start request of a host started for a camera reader
/// (ADR-0012 item 2). Must be the first act of such a start: on macOS a
/// start that ends without taking it is started again by the system every
/// ten seconds (measured, macOS 26).
///
/// Installs the process's one handler for the launch agent's events and
/// waits at most `bound` for the first request; later requests (a reader
/// arriving while this host runs, or one delivered after the bound) are
/// taken by the same handler and ignored. Asked a second time in one
/// process it installs nothing and answers [`LaunchEvent::None`] at once.
/// This is the application's one call site for such events (libraries must
/// not install one, `xpc_events(3)`). Never blocks longer than `bound` and
/// never panics. The answer is for the log only: the caller goes on the
/// same either way. Off macOS: [`LaunchEvent::None`] at once.
#[must_use]
pub fn take_launch_event(bound: std::time::Duration) -> LaunchEvent {
    #[cfg(target_os = "macos")]
    {
        crate::macos::start_request::take_launch_event(bound)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = bound;
        LaunchEvent::None
    }
}

/// Whether this process's login session is the one at the console.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
    /// The session is at the console.
    Yes,
    /// Another session is at the console (fast user switching).
    No,
    /// The system gave no answer that could be read (no graphical session,
    /// or no such entry).
    Unknown,
}

/// Reads once from the system whether this process's session is the
/// console's (ADR-0012 item 2: of several users' agents started by one
/// post, only the console's goes on). On macOS this asks the window
/// server, so it belongs after the one-instance lock. Never panics. Off
/// macOS: [`Console::Yes`].
#[must_use]
pub fn console_session() -> Console {
    #[cfg(target_os = "macos")]
    {
        crate::macos::console::console_session()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Console::Yes
    }
}
