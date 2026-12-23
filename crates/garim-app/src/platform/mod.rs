// SPDX-License-Identifier: GPL-3.0-or-later
//! The per-system code of the tray app and window. Here: settling, at
//! start-up, the display and buses Garim's libraries may see (ADR-0010),
//! the system's colour scheme, the tray ([`build_tray`]), handing an
//! address to the system's own handler for it ([`open`]), switching the
//! system's animation of the window on or off ([`window_animation`];
//! macOS; nothing elsewhere), making the window clear or opaque
//! ([`window_opaque`]; macOS; nothing elsewhere), telling the
//! user that the window could not be opened ([`tell_window_failed`]),
//! raising the loop's threads above the default class
//! ([`raise_loop_thread`]), watching whether the session is locked
//! ([`watch_lock`]; Windows only), joining the console of the
//! terminal Garim was started from ([`attach_parent_console`]; Windows
//! only), and hearing that the user opened Garim again while it runs
//! ([`on_reopen`], with [`ask_running_instance_to_show`] the asking side
//! on Windows; macOS and Windows), and asking the system's open panel
//! for the user's own picture ([`pick_picture`], with [`file_panel`]
//! saying where it exists; macOS and Windows). For a Garim that restarts itself
//! (macOS; the functions do nothing elsewhere): the marker a successor
//! was started with ([`restart_marker`]), whether System Settings or the
//! password dialog is in front ([`frontmost`]), the start of a new
//! instance of this bundle ([`launch_new_instance`]), the event-loop
//! option that keeps a successor or an unattended update start behind
//! ([`event_loop_hook`]), and the
//! system's "reduce motion" setting ([`reduce_motion`]). For updates
//! (macOS; nothing elsewhere): the check at start of Garim's own signature
//! ([`start_self_check`]).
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

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use crate::updater::Place;
use crate::window::tray::TrayHandle;

mod coreml_cache;
#[cfg(target_os = "linux")]
mod linux;
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "only Windows starts a lock watch")
)]
mod lock_watch;
#[cfg(target_os = "macos")]
mod macos;
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS checks itself")
)]
mod self_check;
#[cfg(any(target_os = "macos", windows))]
mod tray_menu;
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS checks an update's bundle")
)]
mod update_bundle;
#[cfg_attr(
    all(not(target_os = "macos"), not(windows), not(test)),
    expect(
        dead_code,
        reason = "only macOS and Windows sweep their update directory"
    )
)]
mod update_dir;
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS swaps in an update")
)]
mod update_swap;
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS unpacks an update")
)]
mod update_unpack;
#[cfg(windows)]
#[expect(
    unsafe_code,
    reason = "the taskbar theme's registry read, the address opener's and the failed window's message box's system calls, the session's lock query, joining the parent's console, the show-window event and the update event (rust.md, the fourth, fifth, sixth, eighth, tenth and eleventh exceptions), and the read of Program Files (rust.md, the exception the coordinator enters for it)"
)]
mod windows;

pub(crate) use coreml_cache::{coreml_dir, entry_name, make_entry, remove_entry, sweep_siblings};
pub use lock_watch::LockWatch;
pub(crate) use update_bundle::{BundleRefusal, UpdateExpected};
pub(crate) use update_dir::update_dir;
pub(crate) use update_swap::{AtPath, InPlaceRefusal, PutBackFor, Swapped, Unmoved};
pub(crate) use update_unpack::UnpackError;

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

/// The processor architecture a build is for, for what differs by it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Arch {
    /// ARM64 (Apple silicon, Windows on ARM).
    Aarch64,
    /// x86-64, and any other architecture.
    X86_64,
}

/// This build's architecture, passed on like [`SYSTEM`].
pub const ARCH: Arch = if cfg!(target_arch = "aarch64") {
    Arch::Aarch64
} else {
    Arch::X86_64
};

/// Which table of the update manifest a build of `system` for `arch` reads:
/// macOS on either architecture the macOS table (an Intel Mac still finds
/// the file and is told it cannot install it: whether an install is
/// offered stays `update_offered`'s answer); Windows the table of its
/// architecture; Linux none.
pub const fn manifest_target(system: System, arch: Arch) -> Option<crate::updater::Target> {
    use crate::updater::Target;
    match (system, arch) {
        (System::Macos, _) => Some(Target::MacosArm64),
        (System::Windows, Arch::X86_64) => Some(Target::WindowsX64),
        (System::Windows, Arch::Aarch64) => Some(Target::WindowsArm64),
        (System::Linux, _) => None,
    }
}

/// Whether, on `system`, an application that reads Garim Camera may start
/// the frame loop while Garim's window is not shown (ADR-0012, amendment
/// on a reader's demand). The window passes the answer to the loop's
/// source as a value, so the source never asks this module itself.
///
/// macOS: yes. Windows: no, until its last entry condition is met:
/// whether another process of the same user can write a readers record is
/// not checked (not decided; ADR-0012). The other two are met (ADR-0012,
/// ADR-0021): while this process's transport is not started, a scan that
/// counts a reader answers an unknown count when another holder has the
/// frames' name, and when the filter is not registered or its
/// registration cannot be read (how soon a change of either reaches the
/// count is in the doc of `garim_vcam::ReaderWatch::readers`), so a reader
/// of another feeder, and a record that outlived an unregistered filter,
/// are not counted while Garim's transport is not started. Linux: no; it
/// has no reader watch.
pub const fn reader_demand(system: System) -> bool {
    matches!(system, System::Macos)
}

/// Whether, on `system`, Garim offers to check for a newer version by
/// itself (ADR-0029): the setting 자동 업데이트 is shown and the schedule
/// runs. macOS and Windows: yes; whether this copy may then check without
/// a press is [`unasked_by`]'s answer. Linux: no; there only a press of the
/// button on 버전 asks. The window and `main` pass the answer on as a
/// value.
pub const fn auto_update(system: System) -> bool {
    matches!(system, System::Macos | System::Windows)
}

/// Whether, on `system`, Settings says under 자동 업데이트 how Garim
/// updates by itself: Windows only, where it downloads by itself and, when
/// its window is opened, says so and then asks Windows to install. The
/// window passes the answer to the settings view as the note's id.
pub const fn auto_update_note(system: System) -> bool {
    matches!(system, System::Windows)
}

/// What decides, on `system`, whether this copy may check and download
/// without a press (ADR-0029), given whether it runs from its installed
/// place (`in_place`, [`installed_place`]) and is a `release` build. macOS:
/// its check at start. Windows: a release build in its installed place,
/// fixed for the run (no check at start runs there). Linux: never. `main`
/// hands the answer to the update handle.
pub const fn unasked_by(system: System, in_place: bool, release: bool) -> crate::updater::Unasked {
    use crate::updater::Unasked;
    match system {
        System::Macos => Unasked::BySelfCheck,
        System::Windows => Unasked::Fixed(in_place && release),
        System::Linux => Unasked::Fixed(false),
    }
}

/// How long a shown window may go without a drawn pass before the keeper
/// takes it for gone, while its interface thread makes no pass at all (or
/// only passes that draw nothing, a second or more apart), where the
/// system's own loops can stall the interface thread while the window
/// stays in view: Windows (a menu's modal loop runs no pass). `None`: the
/// keeper's pass lease alone decides, as on macOS and Linux. The window
/// gives the answer to the keeper as a value (`Timing::stall_bound`).
pub const fn stall_bound(system: System) -> Option<Duration> {
    match system {
        System::Windows => Some(STALL_BOUND),
        System::Macos | System::Linux => None,
    }
}

/// Which settings that send a bare face apply, on `system`, only while
/// Garim's window counts as shown (`Timing::needs_shown`): on Windows a
/// loop that runs while the window does not count as shown (the window is
/// minimised or hidden, the session is locked, it draws no preview (a
/// screen other than the main one or the picker, a set-up step, or while
/// Garim is being launched), or no drawn pass came within the keeper's
/// lease) is given the strong blur in place of "show as is" and covering on in place of
/// covering off, and the user's settings again once the window counts as
/// shown. macOS and Linux: neither; every loop holds the user's settings.
/// The window gives the answer to the keeper as a value.
pub const fn needs_shown(system: System) -> crate::keeper::NeedsShown {
    let windows = matches!(system, System::Windows);
    crate::keeper::NeedsShown {
        as_is: windows,
        covering_off: windows,
    }
}

/// 60 seconds: a judgement, not a measured value (see ADR-0012): long enough
/// that a menu being read does not trip it; it is how long the camera stays
/// on behind an interface thread that hung and a window that was then
/// hidden.
const STALL_BOUND: Duration = Duration::from_secs(60);

/// How long, on `system`, a loop a reader was keeping runs on with the
/// window not shown while the reader count reads a known zero (ADR-0012,
/// rule 3's amendment; `Timing::reader_gone_after`): a reader that
/// reconnects reads as a known zero for a moment. The window gives the
/// answer to the keeper as a value. Decided by the maintainer on
/// 2026-12-04 (macOS and Windows); Linux at zero by the coordinator the
/// same day (Linux is paused; nothing was measured or decided for it).
///
/// - macOS, 500 ms: the count is pushed by a listener within milliseconds,
///   and the only short zeros measured are Chrome's: 80 to 86 ms on an
///   immediate stop and reopen; about 525 ms when the page itself pauses
///   500 ms, which this does not cover. Photo Booth and QuickTime Player
///   changed the count only at a step the user took.
/// - Windows, 2 s: the count is read by a scan about once a second, so the
///   bound spans a scan with margin; on a guest a count was known again 150
///   to 214 ms after a consumer's next start.
/// - Linux, zero: stopped on the first such turn. Nothing was measured or
///   decided for Linux.
pub const fn reader_gone_after(system: System) -> Duration {
    match system {
        System::Macos => Duration::from_millis(500),
        System::Windows => Duration::from_secs(2),
        System::Linux => Duration::ZERO,
    }
}

/// The same as [`reader_gone_after`] for a count that reads unknown
/// (`Timing::reader_unknown_after`): a watch that fails one read answers
/// unknown. macOS and Windows, 6 s: it must exceed one look of the macOS
/// reader watch (5 s) plus a turn of the keeper. Decided by the maintainer
/// on 2026-12-04 (macOS and Windows); Linux at zero by the coordinator the
/// same day (Linux is paused; nothing was measured or decided for it).
pub const fn reader_unknown_after(system: System) -> Duration {
    match system {
        System::Macos | System::Windows => Duration::from_secs(6),
        System::Linux => Duration::ZERO,
    }
}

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

/// The tray menu's own items, in the window's locale.
#[cfg_attr(
    not(any(target_os = "macos", windows)),
    expect(dead_code, reason = "no tray is built here until T4")
)]
pub(crate) struct TrayLabels {
    /// 가림 열기 (`tray-open`).
    pub(crate) open: String,
    /// 설정 (`tray-settings`).
    pub(crate) settings: String,
    /// 도움말 (`tray-help`).
    pub(crate) help: String,
    /// 가림 종료 (`tray-quit`).
    pub(crate) quit: String,
}

/// What the user chose in the tray's menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(
    all(not(any(target_os = "macos", windows)), not(test)),
    expect(dead_code, reason = "no tray sends events here until T4")
)]
pub(crate) enum TrayEvent {
    /// 가림 열기: show the window on its main screen.
    Open,
    /// 설정: show the window on Settings.
    Settings,
    /// 도움말: show the window on Help.
    Help,
    /// 가림 종료: quit, unless an application reads Garim Camera.
    Quit,
}

/// Why there is no tray. No payload: the kind is all that is logged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NoTray {
    /// This build makes no tray on this system yet (Linux: T4, the
    /// tray-host check). The measuring switch `GARIM_MEASURE_NO_TRAY` makes
    /// it on every system.
    NotOnThisSystem,
    /// The system's tray could not be built; logged once where it failed.
    #[cfg_attr(
        all(not(any(target_os = "macos", windows)), not(test)),
        expect(dead_code, reason = "no tray is built here until T4")
    )]
    Failed,
}

/// Builds the system's tray, or says why there is none. Call it on the
/// main thread with the event loop running (eframe's app creator): macOS
/// needs both for a status item, and the Windows tray's hidden window
/// gets its messages from the loop of the thread that made it. `wake` is
/// called, from whichever thread delivers the event, after an event was
/// queued, so a hidden window gets a pass to read it.
#[cfg(target_os = "macos")]
pub(crate) fn build_tray(
    labels: TrayLabels,
    wake: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    macos::build_tray(&labels, wake)
}

/// See the macOS arm.
#[cfg(windows)]
pub(crate) fn build_tray(
    labels: TrayLabels,
    wake: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    windows::build_tray(&labels, wake)
}

/// No tray is built here yet, so closing the window quits (ui-spec 4.3).
#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn build_tray(
    _: TrayLabels,
    _: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    Err(NoTray::NotOnThisSystem)
}

/// An address Garim may hand to the system's own handler. A closed list:
/// the text of each is a constant in the binary; nothing is formatted
/// into it and none comes from input or a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Address {
    /// The maker's homepage, opened in the browser.
    Homepage,
    /// The maker's e-mail address, opened in the mail client.
    Email,
    /// The maker's GitHub page, opened in the browser.
    Github,
    /// Garim's newest release on GitHub, opened in the browser from 버전
    /// when the update check found a newer version (ADR-0026).
    Releases,
    /// The system's camera-privacy pane, where the user turns on camera
    /// access for Garim (macOS) or for desktop apps (Windows).
    CameraSettings,
    /// macOS: the System Settings pane of the camera extension's switch,
    /// by the system's layout ([`settings_layout`]). Never opened
    /// elsewhere: the driver step exists only on macOS.
    CameraExtensionSettings,
}

/// Where macOS's System Settings keeps the camera extension's switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SettingsLayout {
    /// macOS 14: Privacy & Security > Security.
    Sonoma,
    /// macOS 15 and later: General > Login Items & Extensions > Camera
    /// Extensions. Also the answer of every other system, where it is
    /// never used.
    SequoiaOrLater,
}

/// This system's layout of System Settings. On macOS the system's major
/// version is read once per process (a safe `NSProcessInfo` call that
/// cannot fail); elsewhere [`SettingsLayout::SequoiaOrLater`].
pub(crate) fn settings_layout() -> SettingsLayout {
    #[cfg(target_os = "macos")]
    {
        static LAYOUT: std::sync::OnceLock<SettingsLayout> = std::sync::OnceLock::new();
        *LAYOUT.get_or_init(|| layout_for(macos::major_version()))
    }
    #[cfg(not(target_os = "macos"))]
    SettingsLayout::SequoiaOrLater
}

/// The layout of the macOS whose major version is `major`: 14 has the
/// switch under Privacy & Security; 15 moved it to General.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads its version")
)]
fn layout_for(major: isize) -> SettingsLayout {
    if major == 14 {
        SettingsLayout::Sonoma
    } else {
        SettingsLayout::SequoiaOrLater
    }
}

/// The camera extension's switch on macOS 15 and later: General > Login
/// Items & Extensions with the Camera Extensions sheet (measured on macOS
/// 26.6.2; VCam opens the same).
const MACOS_EXTENSION_PANE: &str = "x-apple.systempreferences:com.apple.ExtensionsPreferences?extensionPointIdentifier=com.apple.system_extension.cmio.extension-point";

/// The same switch on macOS 14: Privacy & Security, where its Security
/// section lists the extension to allow (Lantern's address for 13 and 14,
/// `SystemExtensionManager.swift`; the base Garim already opens for the
/// camera pane). Not measured on 14; the sentence names the path.
const MACOS_14_EXTENSION_PANE: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension";

/// The address of the camera extension's switch in `layout`.
#[cfg_attr(
    all(target_os = "linux", not(test)),
    expect(dead_code, reason = "Linux opens nothing (ADR-0010)")
)]
fn extension_pane(layout: SettingsLayout) -> &'static str {
    match layout {
        SettingsLayout::Sonoma => MACOS_14_EXTENSION_PANE,
        SettingsLayout::SequoiaOrLater => MACOS_EXTENSION_PANE,
    }
}

/// The Camera pane of macOS's System Settings, in the form Chromium opens.
const MACOS_CAMERA_PANE: &str =
    "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Camera";

/// The camera-privacy page of Windows' Settings (Microsoft's table of
/// `ms-settings:` addresses; Chromium and Signal open the same).
const WINDOWS_CAMERA_PANE: &str = "ms-settings:privacy-webcam";

impl Address {
    /// The address itself, with its scheme.
    ///
    /// [`Address::CameraSettings`] is the macOS pane in a macOS build and
    /// the Windows page in any other: Linux has no such place, but [`open`]
    /// does nothing there, so its text is never handed to anything.
    /// [`Address::CameraExtensionSettings`] is the pane of this system's
    /// [`settings_layout`], one of two constants.
    #[cfg_attr(
        all(target_os = "linux", not(test)),
        expect(dead_code, reason = "Linux opens nothing (ADR-0010)")
    )]
    pub(crate) fn text(self) -> &'static str {
        match self {
            Address::Homepage => "https://netwalk.me",
            Address::Email => "mailto:sh@netwalk.me",
            Address::Github => "https://github.com/ndotcom",
            Address::Releases => "https://github.com/ndotcom/garim/releases/latest",
            Address::CameraSettings if cfg!(target_os = "macos") => MACOS_CAMERA_PANE,
            Address::CameraSettings => WINDOWS_CAMERA_PANE,
            Address::CameraExtensionSettings => extension_pane(settings_layout()),
        }
    }
}

/// Hands `address` to the system's handler for it (the browser, the mail
/// client, the system's settings). On Windows it returns at once (the
/// call runs on a thread of its own); on macOS it waits for the system's
/// answer. A failure is one warning line that names the kind of address
/// and never its text; nothing is retried. On Linux it does nothing
/// (ADR-0010) and the window offers no link.
///
/// Never call this from an elevated process (the installer must not):
/// the handler for an address is looked up per user, which is a known
/// way to run a chosen program with an elevated caller's rights.
pub(crate) fn open(address: Address) {
    #[cfg(target_os = "macos")]
    macos::open(address);
    #[cfg(windows)]
    windows::open(address);
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = address;
}

/// Switches the system's automatic animation of Garim's window on or off,
/// for the window's next show or hide. On macOS it sets
/// `NSWindow.animationBehavior` on the application's titled windows
/// (`macos::window_animation` says which, and why); elsewhere it does
/// nothing. Call it on the main thread; off it, or with no titled window,
/// it sets nothing and logs one warning line.
pub(crate) fn window_animation(on: bool) {
    #[cfg(target_os = "macos")]
    macos::window_animation(on);
    #[cfg(not(target_os = "macos"))]
    let _ = on;
}

/// Makes Garim's window opaque (`true`) or clear (`false`) and says how
/// many windows it set. A start with no window clears its window before
/// the toolkit's first show, and every show makes it opaque again (the
/// window's `start_unseen` and `set_window_visible`). On macOS it sets
/// `NSWindow.alphaValue` on the application's titled windows, the same
/// windows [`window_animation`] takes; elsewhere it sets nothing. Call it
/// on the main thread; off it nothing is set. Never fails: 0 when nothing
/// was set.
pub(crate) fn window_opaque(opaque: bool) -> usize {
    #[cfg(target_os = "macos")]
    return macos::window_opaque(opaque);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = opaque;
        0
    }
}

/// Clears winit's "undecorated shadow" on Garim's window (Windows only;
/// elsewhere nothing). egui-winit sets that flag for every undecorated
/// window, and winit then moves the client area one pixel down, below the
/// window's own rectangle; an accelerated OpenGL driver (a virtual
/// machine's) has been seen to show nothing of such a window. With the flag clear the client area is the
/// window. The system's drop shadow round the window goes with it.
/// Called once, from the window's creator: nothing in Garim sets the flag
/// again (no decorations command, no second viewport). Never fails:
/// without a window nothing is done.
pub(crate) fn clear_undecorated_shadow(cc: &eframe::CreationContext<'_>) {
    #[cfg(windows)]
    {
        use winit::platform::windows::WindowExtWindows as _;
        if let Some(window) = cc.winit_window() {
            window.set_undecorated_shadow(false);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = cc;
    }
}

/// The executable's icon group, as `build_icon_res.rs` numbers it (Windows;
/// the bin's own tests read it here to prove the group is linked).
#[cfg(any(windows, test))]
pub const ICON_GROUP: u16 = 1;

/// Where the window's icons came from.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconSource {
    /// The executable's own icon group.
    Resource,
    /// The bundled picture's pixels (a build that links no icon group).
    Pixels,
    /// None could be made.
    Missing,
}

/// The window's small icon (title bar, Alt+Tab) and big icon (taskbar).
#[cfg(any(windows, test))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowIcons<T> {
    pub(crate) small: Option<T>,
    pub(crate) big: Option<T>,
}

/// Both of the resource when both loaded; else the pixels' icon for both
/// when it can be made (one picture, never a mix); else none. `pixels` is
/// called only when the resource falls short.
#[cfg(any(windows, test))]
fn choose_icons<T: Clone>(
    found: WindowIcons<T>,
    pixels: impl FnOnce() -> Option<T>,
) -> (IconSource, WindowIcons<T>) {
    if found.small.is_some() && found.big.is_some() {
        return (IconSource::Resource, found);
    }
    match pixels() {
        Some(icon) => (
            IconSource::Pixels,
            WindowIcons {
                small: Some(icon.clone()),
                big: Some(icon),
            },
        ),
        None => (
            IconSource::Missing,
            WindowIcons {
                small: None,
                big: None,
            },
        ),
    }
}

/// Sets the window's small and big icons from the executable's icon group
/// (Windows only; elsewhere nothing), among the creator's first steps. On
/// Windows the viewport carries no icon (`chrome::viewport`), so eframe
/// sets none after: icons set by `WM_SETICON` from pixels have been seen
/// to leave the taskbar button generic after the shell restarts, and the
/// group is the artwork drawn for each size. The small one is loaded at 16
/// pixels times the window's scale at creation, the big one at the
/// system's default size; nothing is set again on a scale change. When the
/// group cannot be read, `pixels` stands for both. Never fails: without a
/// window nothing is set.
pub(crate) fn set_window_icons(
    cc: &eframe::CreationContext<'_>,
    pixels: impl FnOnce() -> Option<egui::IconData>,
) {
    #[cfg(windows)]
    {
        use winit::dpi::PhysicalSize;
        use winit::platform::windows::{IconExtWindows as _, WindowExtWindows as _};
        use winit::window::Icon;
        let Some(window) = cc.winit_window() else {
            log_icon_source(IconSource::Missing);
            return;
        };
        let side = (16.0 * window.scale_factor()).round().clamp(16.0, 256.0) as u32;
        let size = PhysicalSize::new(side, side);
        let found = WindowIcons {
            small: Icon::from_resource(ICON_GROUP, Some(size)).ok(),
            big: Icon::from_resource(ICON_GROUP, None).ok(),
        };
        let (source, icons) = choose_icons(found, || {
            pixels().and_then(|data| Icon::from_rgba(data.rgba, data.width, data.height).ok())
        });
        log_icon_source(source);
        window.set_window_icon(icons.small);
        window.set_taskbar_icon(icons.big);
    }
    #[cfg(not(windows))]
    {
        let _ = (cc, pixels);
    }
}

/// One line of fixed words when the window's icons are not the
/// executable's own.
#[cfg(windows)]
fn log_icon_source(source: IconSource) {
    // A measuring build's line, never merged: the guest's rows read which
    // source ran on every start.
    let from = match source {
        IconSource::Resource => "resource",
        IconSource::Pixels => "pixels",
        IconSource::Missing => "missing",
    };
    tracing::info!(from, "the window's icons");
    match source {
        IconSource::Resource => {}
        IconSource::Pixels => {
            tracing::debug!("the window's icons are the bundled picture: no icon group was read");
        }
        IconSource::Missing => {
            tracing::warn!("the window has no icons of its own: no icon group and no picture");
        }
    }
}

/// Whether, on `system`, Garim can ask the system's open panel for a
/// picture ([`pick_picture`]): macOS and Windows. The window shows its
/// add link only where this is true.
pub const fn file_panel(system: System) -> bool {
    matches!(system, System::Macos | System::Windows)
}

/// The thread-starting function [`pick_picture`] waits on the panel with:
/// the window's own spawn seam, so every thread it starts goes one way.
pub type SpawnFn<'a> = &'a dyn Fn(Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// What [`pick_picture`] calls with the chosen file, or `None`.
pub type PickDone = Box<dyn FnOnce(Option<PathBuf>) + Send>;

/// Opens the system's open panel for one PNG or JPEG file, without
/// blocking (ADR-0030): the panel is built and shown on the calling thread,
/// which must be the main thread (on macOS a sheet on `parent`), and a
/// thread started through `spawn` waits for its answer and calls `done`
/// with the chosen file's path, or `None` on a cancel. `filter_name` is the
/// file type's name the panel shows.
///
/// `done` is called exactly once in every case: also with `None` when the
/// waiting thread cannot start, when it panics, and at once on a system
/// with no panel ([`file_panel`]). If the process ends while the panel is
/// open, the waiting thread ends with it and `done` is not called.
///
/// The path is handed to `done` only: it is never logged, put in a span
/// or a panic message, or kept here.
pub fn pick_picture(
    parent: Option<&eframe::Frame>,
    filter_name: &str,
    spawn: SpawnFn<'_>,
    done: PickDone,
) {
    #[cfg(any(target_os = "macos", windows))]
    {
        let mut dialog =
            rfd::AsyncFileDialog::new().add_filter(filter_name, &["png", "jpg", "jpeg"]);
        if let Some(frame) = parent {
            dialog = dialog.set_parent(frame);
        }
        let picked = dialog.pick_file();
        wait_on_thread(
            Box::pin(async move { picked.await.map(|file| file.path().to_path_buf()) }),
            spawn,
            done,
        );
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = (parent, filter_name, spawn);
        drop(Answer::new(done));
    }
}

/// Holds [`pick_picture`]'s `done` so that it is called once: with the
/// answer, or with `None` when the holder is dropped unanswered (a thread
/// that never started, a panic).
struct Answer(Option<PickDone>);

impl Answer {
    fn new(done: PickDone) -> Self {
        Self(Some(done))
    }

    #[cfg_attr(
        all(not(any(target_os = "macos", windows)), not(test)),
        expect(dead_code, reason = "only macOS and Windows have a panel")
    )]
    fn give(mut self, picked: Option<PathBuf>) {
        if let Some(done) = self.0.take() {
            done(picked);
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(done) = self.0.take() {
            done(None);
        }
    }
}

/// The panel's answer as a future that may be awaited on another thread
/// (rfd's own example hands it to a thread pool).
type Picked = std::pin::Pin<Box<dyn std::future::Future<Output = Option<PathBuf>> + Send>>;

/// Starts, through `spawn`, a thread that waits for `picked` and calls
/// `done` with it. A thread that cannot start answers `None` at once, with
/// one warning that names the error's kind.
#[cfg_attr(
    all(not(any(target_os = "macos", windows)), not(test)),
    expect(dead_code, reason = "only macOS and Windows have a panel")
)]
fn wait_on_thread(picked: Picked, spawn: SpawnFn<'_>, done: PickDone) {
    let answer = Answer::new(done);
    let job = Box::new(move || answer.give(block_on(picked)));
    if let Err(err) = spawn(job) {
        tracing::warn!(kind = ?err.kind(), "the open panel's waiting thread could not start");
    }
}

/// Wakes the thread that waits on the panel by unparking it; a spurious
/// unpark only makes the loop poll once more.
#[cfg_attr(
    all(not(any(target_os = "macos", windows)), not(test)),
    expect(dead_code, reason = "only macOS and Windows have a panel")
)]
struct Unpark(std::thread::Thread);

impl std::task::Wake for Unpark {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &std::sync::Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls `picked` on the calling thread, parking between polls, until it
/// is ready: a dozen lines in place of an async runtime.
#[cfg_attr(
    all(not(any(target_os = "macos", windows)), not(test)),
    expect(dead_code, reason = "only macOS and Windows have a panel")
)]
fn block_on(mut picked: Picked) -> Option<PathBuf> {
    let waker = std::task::Waker::from(std::sync::Arc::new(Unpark(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    loop {
        if let std::task::Poll::Ready(answer) = picked.as_mut().poll(&mut cx) {
            return answer;
        }
        std::thread::park();
    }
}

/// Starts the check at start on its own thread (macOS; nothing elsewhere:
/// the verdict stays pending, which permits nothing). Never blocks; the
/// verdict lands in `holder` once, with one log line. Tests must not call
/// it: it would check the test process on a thread nobody joins.
pub fn start_self_check(holder: crate::updater::SelfCheck) {
    #[cfg(target_os = "macos")]
    macos::start_self_check(holder);
    #[cfg(not(target_os = "macos"))]
    let _ = holder;
}

/// How this start's sweep of the update directory stands. No download may
/// start before it has ended clean (ADR-0029: a left-over `<file>.part`
/// would fail every download, and the swap refuses to install over
/// left-overs).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SweepState {
    /// The sweep's thread has not ended.
    Running,
    /// Nothing of Garim's was left in the directory.
    #[cfg_attr(
        all(not(target_os = "macos"), not(windows), not(test)),
        expect(dead_code, reason = "only macOS and Windows sweep")
    )]
    Clean,
    /// Something of Garim's stayed, the directory was refused, the sweep
    /// failed, or no sweep ran.
    NotClean,
}

/// Removes an update's left-overs from Garim's update directory (ADR-0029,
/// R7, and its "Amendment, 2026-12-14 (fourth): which start sweeps the
/// update directory"), if this process runs from `/Applications/Garim.app`: on a
/// thread of its own, by exact names, logging the outcome by kind and
/// count and never a name or a path. Call it only after the one-instance
/// lock was taken. Returns at once: the gate is decided on the calling
/// thread (the executable's canonical path and the cache directory's name;
/// nothing is listed there), the sweep runs on the thread. A thread that
/// cannot be started, or a sweep that panics, is one warning line; the
/// start goes on. On Windows the same, for a copy under Program Files and
/// a Setup's names (`clear_leftovers_off_macos`). Where no Garim installs
/// itself: nothing. Tests must not call it: it would look at, and on
/// Windows delete in, the real update directory.
///
/// The handle it returns says how the sweep stands, read without waiting
/// (no download starts before it reads clean). A copy that sweeps nothing
/// (not installed, no cache directory, Linux) gets [`SweepHandle::none`]:
/// no offer exists there anyway.
pub fn clear_update_leftovers() -> SweepHandle {
    #[cfg(target_os = "macos")]
    {
        let Some(dir) = dir_to_sweep(
            std::env::current_exe().and_then(std::fs::canonicalize),
            update_dir::update_dir(),
        ) else {
            return SweepHandle::none();
        };
        start_sweep(
            move || sweep_and_log(&dir),
            |job| {
                std::thread::Builder::new()
                    .name("garim-update-sweep".to_owned())
                    .spawn(job)
                    .map(drop)
            },
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        clear_leftovers_off_macos()
    }
}

/// [`clear_update_leftovers`] on Windows: only when this copy runs from
/// under Program Files ([`installed_place`]), in
/// `%LOCALAPPDATA%\me.netwalk.garim\update`, by the same sweep and on the
/// same named thread as macOS's: the files of a Setup's name (and with
/// `.part`), and, since the sweep is shared, the directories named `new`,
/// `old` or `refused` (any case) with their trees, which are macOS's
/// names; nothing on Windows creates them. The sweep deletes; it renames
/// and moves nothing, follows no link and leaves the directory. Tests must
/// not call it: it would delete in the real update directory; they sweep
/// scratch directories through `update_dir::sweep`.
#[cfg(windows)]
fn clear_leftovers_off_macos() -> SweepHandle {
    if installed_place(System::Windows) != Some(true) {
        return SweepHandle::none();
    }
    let (Some(dir), Some(target)) = (
        update_dir::update_dir(),
        manifest_target(System::Windows, ARCH),
    ) else {
        return SweepHandle::none();
    };
    let rule = crate::updater::update_file_rule(target);
    start_sweep(
        move || sweep_by_rule_and_log(&dir, rule),
        |job| {
            std::thread::Builder::new()
                .name("garim-update-sweep".to_owned())
                .spawn(job)
                .map(drop)
        },
    )
}

/// Linux sweeps nothing.
#[cfg(not(any(target_os = "macos", windows)))]
fn clear_leftovers_off_macos() -> SweepHandle {
    SweepHandle::none()
}

/// The sweep the Windows window runs before each download, after the
/// start's own has ended: the same sweep as the start's on Windows (a copy
/// under Program Files, a Setup's names, its own named thread), so that a
/// Setup left by an earlier start or a killed run is gone before a new one
/// is fetched. Returns at once with the sweep's handle. Every other system:
/// [`SweepHandle::none`] (no window there downloads through it). Tests must
/// not call it on Windows: it would delete in the real update directory.
pub fn sweep_before_download() -> SweepHandle {
    #[cfg(windows)]
    return clear_leftovers_off_macos();
    #[cfg(not(windows))]
    SweepHandle::none()
}

/// What a sweep's job hands to: the thread builder in the product, a
/// double in tests.
type SweepSpawn = fn(Box<dyn FnOnce() + Send>) -> io::Result<()>;

/// This start's sweep, read without waiting.
#[derive(Clone)]
pub struct SweepHandle(Arc<Mutex<SweepHeld>>);

/// The sweep's state and the wake its end calls, under one lock.
type SweepHeld = (SweepState, Option<Arc<dyn Fn() + Send + Sync>>);

impl SweepHandle {
    /// How the sweep stands now.
    pub(crate) fn read(&self) -> SweepState {
        self.lock().0
    }

    /// Called once by the window; the sweep's end calls it (not called when
    /// the sweep had ended before). One lock holds the state and the wake,
    /// so a wake set while the sweep ends is not lost.
    pub(crate) fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let mut held = self.lock();
        if held.0 == SweepState::Running {
            held.1 = Some(wake);
        }
    }

    /// The state a sweep ends in; then the wake, with no lock held.
    #[cfg_attr(
        all(not(target_os = "macos"), not(windows), not(test)),
        expect(dead_code, reason = "only macOS and Windows sweep")
    )]
    pub(crate) fn end(&self, ended: SweepState) {
        let wake = {
            let mut held = self.lock();
            held.0 = ended;
            held.1.take()
        };
        if let Some(wake) = wake {
            wake();
        }
    }

    /// A handle already ended; [`SweepHandle::none`] and the tests are built
    /// on it.
    pub(crate) fn ended(ended: SweepState) -> SweepHandle {
        SweepHandle(Arc::new(Mutex::new((ended, None))))
    }

    /// A handle of a start that swept nothing: ended, not clean. Public for
    /// the development example's parts.
    pub fn none() -> SweepHandle {
        SweepHandle::ended(SweepState::NotClean)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SweepHeld> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Starts `sweep` through `spawn` and returns its handle, `Running` until
/// the job ends it. A job that panics, and a spawn that fails, end it not
/// clean, each with one warning line.
#[cfg_attr(
    all(not(target_os = "macos"), not(windows), not(test)),
    expect(dead_code, reason = "only macOS and Windows sweep")
)]
fn start_sweep(
    sweep: impl FnOnce() -> update_dir::Swept + Send + 'static,
    spawn: SweepSpawn,
) -> SweepHandle {
    let handle = SweepHandle(Arc::new(Mutex::new((SweepState::Running, None))));
    let ends = handle.clone();
    let job = Box::new(move || {
        // The payload is not read or logged here. The standard panic hook
        // still prints a panic's message to standard error, as for every
        // thread of the app; `sweep` is written never to panic.
        let ended = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(sweep)) {
            Ok(swept) => sweep_ended(&swept),
            Err(_) => {
                tracing::warn!("the update directory's sweep panicked");
                SweepState::NotClean
            }
        };
        end_sweep(&ends, ended);
    });
    if spawn(job).is_err() {
        tracing::warn!("the update directory's sweep could not be started");
        end_sweep(&handle, SweepState::NotClean);
    }
    handle
}

/// Ends `handle` in `ended`, with one line by kind when it is not clean.
#[cfg_attr(
    all(not(target_os = "macos"), not(windows), not(test)),
    expect(dead_code, reason = "only macOS and Windows sweep")
)]
fn end_sweep(handle: &SweepHandle, ended: SweepState) {
    if ended == SweepState::NotClean {
        tracing::warn!("the update directory was not left clean");
    }
    handle.end(ended);
}

/// How a sweep that ran ends: clean when nothing of Garim's stayed (entries
/// that are not Garim's do not bar: they are not its files).
#[cfg_attr(
    all(not(target_os = "macos"), not(windows), not(test)),
    expect(dead_code, reason = "only macOS and Windows sweep")
)]
fn sweep_ended(swept: &update_dir::Swept) -> SweepState {
    match swept {
        update_dir::Swept::Absent | update_dir::Swept::Done { stuck: 0, .. } => SweepState::Clean,
        update_dir::Swept::Done { .. } | update_dir::Swept::Refused => SweepState::NotClean,
    }
}

/// Whether the running program is the installed bundle's: `exe`, the
/// canonical path of the executable, lies in `/Applications/Garim.app`
/// ([`in_applications`]). A path that could not be learned is `false`.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
fn runs_installed(exe: io::Result<std::path::PathBuf>) -> bool {
    exe.is_ok_and(|exe| in_applications(&exe))
}

/// The directory to sweep, or `None`: `dir` only when the program runs
/// installed ([`runs_installed`] of `exe`) and the system names a cache
/// directory. The whole gate of [`clear_update_leftovers`], pure.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
fn dir_to_sweep(
    exe: io::Result<std::path::PathBuf>,
    dir: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    if runs_installed(exe) { dir } else { None }
}

/// One sweep of `dir` with its log line, the sweep thread's whole job:
/// counts on success, one warning on a refusal, nothing when there is no
/// directory (the ordinary case). No name or path is logged. Returns what
/// it logged, which ends the sweep's handle.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
fn sweep_and_log(dir: &Path) -> update_dir::Swept {
    sweep_by_rule_and_log(
        dir,
        crate::updater::update_file_rule(crate::updater::Target::MacosArm64),
    )
}

/// [`sweep_and_log`] with the file-name rule of the build's target: a
/// zip's on macOS, a Setup's on Windows.
#[cfg_attr(
    all(not(target_os = "macos"), not(windows), not(test)),
    expect(
        dead_code,
        reason = "only macOS and Windows sweep their update directory"
    )
)]
fn sweep_by_rule_and_log(dir: &Path, is_left_over: fn(&str) -> bool) -> update_dir::Swept {
    let swept = update_dir::sweep(dir, is_left_over);
    match swept {
        update_dir::Swept::Done {
            removed,
            stuck,
            foreign,
        } => tracing::info!(removed, stuck, foreign, "update directory swept"),
        update_dir::Swept::Refused => tracing::warn!("update directory not swept"),
        update_dir::Swept::Absent => {}
    }
    swept
}

/// Tells the user, where the system has a way and somebody can see it,
/// that the window could not be opened: on Windows one message box with
/// `title` and `text`, shown only when this process's window station is
/// visible (a service session or an SSH log-in has none, and a box there
/// would wait for a click nobody can give). Returns when the box is
/// closed, or at once when none is shown; a box that cannot be shown is
/// not reported. Does nothing on macOS and Linux.
///
/// Call it on the main thread, once, only when a window was asked for and
/// its drawing surface could not be made, with fixed strings from the
/// translations (rust.md, the sixth exception); a start that asked for no
/// window must never call it. Tests must not call it.
pub fn tell_window_failed(title: &str, text: &str) {
    #[cfg(windows)]
    windows::tell_window_failed(title, text);
    #[cfg(not(windows))]
    let _ = (title, text);
}

/// Joins the console of the process that started Garim, if it has
/// one, so what Garim writes to its standard error shows there
/// (Windows, where Garim is a GUI-subsystem program and gets no
/// console of its own; nothing on other systems), unless Garim's
/// standard error is a disk file or a pipe: then the parent redirected
/// it and no console is joined, because the attach would replace it.
/// With no such console nothing happens, and the log goes only where
/// standard handles the parent passed point (nowhere, on a double
/// click). Called once by `main`
/// before anything is written, and not for a start by the camera
/// (rust.md, the tenth exception). Tests must not call it.
pub fn attach_parent_console() {
    #[cfg(windows)]
    windows::attach_parent_console();
}

/// Starts this system's lock watch: on Windows a thread that asks the
/// session service about once a second whether the current session is
/// locked and calls `report` with each change (`true` locked, `false` not;
/// ADR-0012, the amendment on a locked screen); `None` elsewhere, and on
/// Windows when the thread cannot be started (logged). Returns at once: no
/// look is awaited. Dropping the watch stops it without waiting; a lock it
/// reported is cleared once as its thread ends, and given up after three
/// looks in a row with no answer. A panic in a look or in `report` ends
/// the watch for the process's life: the lock is cleared and nothing
/// watches again; an error line for each panic is the trace.
///
/// What "locked" means on Windows, by the session's lock flags: a lock by
/// the user, and a disconnected session, read locked; the UAC secure
/// desktop and a running screen saver do not (with "on resume, display
/// log-on screen" the session locks when the saver ends). For about 9 s
/// after an automatic log-on the flags read unlocked while the log-on
/// screen still shows. A lock is seen up to a second after it happens,
/// plus a turn of the keeper, and a Garim started behind a lock with its
/// window shown may open its camera until the first look that answers
/// lands. Not measured: an unlock typed by a user, sleep and wake, fast
/// user switching, a Remote Desktop connection to the same session, real
/// hardware, a second build.
#[cfg(windows)]
pub fn watch_lock(report: Box<dyn Fn(bool) + Send>) -> Option<LockWatch> {
    LockWatch::start(Box::new(windows::session_reading), report)
}

/// See the Windows arm.
#[cfg(not(windows))]
pub fn watch_lock(report: Box<dyn Fn(bool) + Send>) -> Option<LockWatch> {
    let _ = report;
    None
}

/// Keeps the system's "open Garim again" notice wired to a callback;
/// dropping it unwires it. macOS and Windows; Linux has none.
///
/// On macOS it holds a main-thread object and is neither `Send` nor
/// `Sync`: make it, keep it and drop it on the main thread. On Windows
/// dropping it tells the watch's thread to stop and does not wait for it.
pub struct ReopenHook {
    #[cfg(target_os = "macos")]
    _handler: macos::ReopenHandler,
    #[cfg(windows)]
    _watch: windows::ShowWatch,
    #[cfg(not(any(target_os = "macos", windows)))]
    _not_built: (),
}

/// Calls `reopened` each time the user opens Garim while it runs; `None`
/// when the hook could not be made (logged once). macOS: the "reopen
/// application" Apple event that LaunchServices sends the running
/// application; the callback is called on the main thread. Windows: a
/// window start sets a named event in the session's namespace
/// ([`ask_running_instance_to_show`], ADR-0010), and a thread of the
/// hook's own calls `reopened` for each signal it wakes to (signals set
/// close together may be seen as one). While another object holds that
/// name nothing is signalled and the thread tries again, every 50 ms at
/// first, then about once a second; any other failure to make the event
/// ends the watch, and there is then no activation until Garim is started
/// again. Linux: `None`.
///
/// On macOS call it on the main thread once launching has finished
/// (eframe's app creator is such a place): the handler then replaces
/// AppKit's own, which un-minimised a window. The callback should only
/// hand the notice on (a send on a channel, a wake of the window): on
/// macOS it runs inside the system's event dispatch. A panic of it is
/// caught and logged as one fixed line. In tests, one macOS test in
/// `platform/macos.rs` registers a handler, dispatches to it and removes
/// it, and the Windows tests in `platform/windows.rs` start watches under
/// names of their own; nothing else in tests may wire the hook.
#[cfg(target_os = "macos")]
pub fn on_reopen(reopened: Box<dyn Fn() + Send>) -> Option<ReopenHook> {
    let handler = macos::ReopenHandler::install(reopened)?;
    Some(ReopenHook { _handler: handler })
}

/// See the macOS arm.
#[cfg(windows)]
pub fn on_reopen(reopened: Box<dyn Fn() + Send>) -> Option<ReopenHook> {
    let watch = windows::ShowWatch::start(reopened)?;
    Some(ReopenHook { _watch: watch })
}

/// See the macOS arm: `None` here.
#[cfg(not(any(target_os = "macos", windows)))]
pub fn on_reopen(reopened: Box<dyn Fn() + Send>) -> Option<ReopenHook> {
    let _ = reopened;
    None
}

/// Asks a Garim that already runs in this session to show its window
/// (Windows: sets its named event if one exists; nothing on other
/// systems, and nothing when no Garim made the event). Carries nothing,
/// and any failure is silent: the start goes on to try the lock. Called
/// by a window start after it is known that this process
/// may feed the camera and before the one-instance lock is tried
/// (ADR-0021, "Who may feed"); never by a start by the camera. Tests must
/// not call it: it would reach a Garim running on the machine.
pub fn ask_running_instance_to_show() {
    #[cfg(windows)]
    windows::ask_running_instance_to_show();
}

/// The environment variable a Garim that launches a Garim gives it. A
/// Garim that restarts itself gives its successor `front` when the
/// successor should take the front, `back` when it should open behind,
/// and `back-silent` when it is an unattended update start whose window
/// was never shown (ADR-0029, the amendment of the third word): that
/// successor opens behind and has no window. The words of an update's
/// start (ADR-0029, R5), `update-silent` and `update-pressed`, make a
/// start that holds the starts of readers and may restart itself once by
/// the ordinary rule. Anyone who starts Garim can set the variable; a
/// forged `front` or `back` can only make a Garim that never restarts
/// itself (a successor does not restart again) and, with `back`, one that
/// does not take the front at start; a forged `update-silent` or
/// `update-pressed` makes a start that holds the starts of readers for at
/// most `READER_HOLD_BOUND` and may restart itself at most once by the
/// ordinary rule, and a forged `update-silent` one that, on macOS, starts
/// with no window and sits in the tray; a forged `back-silent` makes a
/// Garim that never restarts and sits in the tray, reachable by the tray,
/// a second start or the system's reopen.
pub(crate) const RESTART_MARKER: &str = "GARIM_RESTARTED";

/// What [`restart_marker`] found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RestartMarker {
    /// This process was started by a Garim that restarted itself.
    pub successor: bool,
    /// It should take the front at start (`front`); `false` for `back`,
    /// `back-silent` and a process that is not a successor.
    pub activate: bool,
    /// It is the successor of an unattended update start whose window was
    /// never shown (`back-silent`); `false` for every other value.
    pub silent: bool,
    /// The word of an update start, if the variable held one; `None` for
    /// the successors' words and anything else. Read by the window: the
    /// hold of readers; and, with a window never shown, the restart rule.
    pub update_start: Option<UpdateStart>,
}

/// Which update start a Garim was launched as (ADR-0029, R5 and section 10).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UpdateStart {
    /// Installed with nobody asking: the word `update-silent`.
    Unattended,
    /// Installed on the user's press: the word `update-pressed`.
    Pressed,
}

/// Reads [`RESTART_MARKER`] from this process's environment. Read once, by
/// `main`; never fails: anything but exactly `front`, `back` or
/// `back-silent` is "not a successor".
pub fn restart_marker() -> RestartMarker {
    marker_of(std::env::var_os(RESTART_MARKER).as_deref())
}

/// The marker a value of [`RESTART_MARKER`] stands for.
fn marker_of(value: Option<&std::ffi::OsStr>) -> RestartMarker {
    let is = |word: &str| value == Some(std::ffi::OsStr::new(word));
    RestartMarker {
        successor: is("front") || is("back") || is("back-silent"),
        activate: is("front"),
        silent: is("back-silent"),
        update_start: if is("update-silent") {
            Some(UpdateStart::Unattended)
        } else if is("update-pressed") {
            Some(UpdateStart::Pressed)
        } else {
            None
        },
    }
}

/// What a Garim that restarts itself hands on to its successor in
/// [`RESTART_MARKER`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handed {
    /// `front`: the successor takes the front at start.
    Front,
    /// `back`: the successor opens behind.
    Back,
    /// `back-silent`: an unattended update start whose window was never
    /// shown; the successor opens behind and has no window.
    BackSilent,
}

impl Handed {
    /// The marker's word for it.
    #[cfg_attr(
        all(not(target_os = "macos"), not(test)),
        expect(dead_code, reason = "only macOS restarts itself")
    )]
    fn word(self) -> &'static str {
        match self {
            Handed::Front => "front",
            Handed::Back => "back",
            Handed::BackSilent => "back-silent",
        }
    }

    /// Whether the launch asks the system to bring the successor forward.
    pub fn activates(self) -> bool {
        self == Handed::Front
    }
}

/// Which application is in front, as far as a restart cares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Frontmost {
    /// Neither System Settings nor the password dialog.
    Clear,
    /// System Settings or the password dialog: a restart would take the
    /// user's place there.
    Busy,
    /// The system named no application or no bundle.
    Unknown,
}

/// What is in front (macOS: the frontmost application's bundle
/// identifier); `Clear` on other systems, where nothing restarts. Tests
/// must not call it: it asks the running system.
pub fn frontmost() -> Frontmost {
    #[cfg(target_os = "macos")]
    return macos::frontmost();
    #[cfg(not(target_os = "macos"))]
    Frontmost::Clear
}

/// System Settings and the password dialog are busy; no bundle is
/// unknown; anything else is clear.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads the frontmost application")
)]
fn frontmost_of(bundle: Option<&str>) -> Frontmost {
    match bundle {
        Some("com.apple.systempreferences" | "com.apple.SecurityAgent") => Frontmost::Busy,
        Some(_) => Frontmost::Clear,
        None => Frontmost::Unknown,
    }
}

/// What the system reported about [`launch_new_instance`] or
/// [`launch_installed_bundle`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Launch {
    /// The system reported no error.
    Launched,
    /// The system reported an error, or the call was not made.
    Refused,
}

/// Starts a new instance of this process's own application bundle, with
/// this process's environment and [`RESTART_MARKER`] set to `handed`'s
/// word; the system brings it forward exactly when `handed` activates.
/// `Launched` is not evidence that a successor lives: the caller checks
/// the one-instance lock for that. The bundle is the one around the
/// canonical executable path, found by its layout alone
/// (`<name>.app/Contents/MacOS/<exe>`); where it lies is not checked
/// (the camera driver's own check of an installed bundle also requires
/// the Applications folder). Without such a bundle nothing is asked and
/// `done` gets `Refused`; on other systems too. Only ever this process's
/// own bundle is started. Tests must not call it: it starts an
/// application.
///
/// `done` may be called on the calling thread before this function
/// returns (no bundle; every system but macOS), so the caller must not
/// hold across the call a borrow or a lock that `done` takes. On macOS it
/// is otherwise called from a thread of a system queue and must not
/// panic. The system gives no promise that it is called exactly once.
pub fn launch_new_instance(handed: Handed, done: Box<dyn Fn(Launch) + Send + Sync>) {
    #[cfg(target_os = "macos")]
    macos::launch_new_instance(handed, done);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = handed;
        done(Launch::Refused);
    }
}

/// The application bundle around `exe`, when `exe` lies in a bundle's
/// layout: its parent is named `MacOS`, that one's parent `Contents`,
/// and the third parent ends in `.app`. Where the bundle lies is not
/// checked.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS restarts itself")
)]
fn bundle_of(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let named = |path: Option<&std::path::Path>, name: &str| {
        path.and_then(std::path::Path::file_name) == Some(std::ffi::OsStr::new(name))
    };
    let mut parents = exe.ancestors().skip(1);
    let laid_out = named(parents.next(), "MacOS") && named(parents.next(), "Contents");
    let bundle = parents.next()?;
    let is_app = bundle.extension() == Some(std::ffi::OsStr::new("app"));
    (laid_out && is_app).then(|| bundle.to_path_buf())
}

/// The successor's environment: `vars` (this process's) without entries
/// whose name or value is not UTF-8, with [`RESTART_MARKER`] set to
/// `handed`'s word in place of any inherited one.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS restarts itself")
)]
fn successor_environment(
    vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    handed: Handed,
) -> Vec<(String, String)> {
    environment_marked(vars, handed.word())
}

/// The environment of an update's start: `vars` (this process's) without
/// entries whose name or value is not UTF-8, with [`RESTART_MARKER`] set to
/// `start`'s word in place of any inherited one.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS launches an installed update")
)]
fn update_environment(
    vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    start: UpdateStart,
) -> Vec<(String, String)> {
    let word = match start {
        UpdateStart::Unattended => "update-silent",
        UpdateStart::Pressed => "update-pressed",
    };
    environment_marked(vars, word)
}

/// `vars` without entries whose name or value is not UTF-8 and without any
/// inherited [`RESTART_MARKER`], plus the marker with `word`: a Garim that
/// launches a Garim never hands on the marker it was given.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS launches a Garim")
)]
fn environment_marked(
    vars: impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)>,
    word: &str,
) -> Vec<(String, String)> {
    let mut environment: Vec<(String, String)> = vars
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .filter(|(name, _)| name != RESTART_MARKER)
        .collect();
    environment.push((RESTART_MARKER.to_owned(), word.to_owned()));
    environment
}

/// Starts the bundle at `/Applications/Garim.app` as a new instance with
/// [`RESTART_MARKER`] set to the word of `start` (ADR-0029, R6), not this
/// process's own bundle: during the hand-over the running bundle has been
/// moved aside. `activate` as [`launch_new_instance`]'s: the system brings
/// it forward. Answers through `done` under that function's contract: it
/// may be called on the calling thread before this function returns; on
/// macOS otherwise from a thread of a system queue, where it must not
/// panic; the system gives no promise that it is called exactly once; and
/// `Launched` is not evidence that a successor lives. Where no Garim
/// installs itself, `done` gets `Refused` at once. Tests must not call it
/// on macOS: it starts an application.
pub(crate) fn launch_installed_bundle(
    start: UpdateStart,
    activate: bool,
    done: Box<dyn Fn(Launch) + Send + Sync>,
) {
    #[cfg(target_os = "macos")]
    macos::launch_installed_bundle(
        update_environment(std::env::vars_os(), start),
        activate,
        done,
    );
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (start, activate);
        done(Launch::Refused);
    }
}

/// For a successor marked `back` or `back-silent`, and for an unattended
/// update start (`update-silent`), on macOS, the hook that builds the
/// event loop with winit's activation at launch off, so the start opens
/// behind and, when it starts with no window, takes nothing from the
/// application in front; `None` otherwise (`front`, `update-pressed`, no
/// word) and on other systems.
pub fn event_loop_hook(marker: RestartMarker) -> Option<eframe::EventLoopBuilderHook> {
    let behind = marker.successor && !marker.activate;
    if !behind && marker.update_start != Some(UpdateStart::Unattended) {
        return None;
    }
    #[cfg(target_os = "macos")]
    return Some(macos::event_loop_hook());
    #[cfg(not(target_os = "macos"))]
    None
}

/// Whether the user asked the system to reduce motion (macOS); `false`
/// on other systems.
pub fn reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    return macos::reduce_motion();
    #[cfg(not(target_os = "macos"))]
    false
}

/// The one line a failed open writes: the address's kind and the
/// system's code, if any; never the address, which is the user's
/// business with the program it opens in.
#[cfg_attr(
    all(target_os = "linux", not(test)),
    expect(dead_code, reason = "Linux opens nothing (ADR-0010)")
)]
fn log_failure(address: Address, code: Option<i64>) {
    tracing::warn!(kind = ?address, code, "could not open an address");
}

/// One of the loop's two threads (`pipeline`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LoopThread {
    /// The thread that runs detection and plans the cover.
    Inference,
    /// The thread that composes and sends each frame.
    Output,
}

/// What one part of raising a thread did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RaiseStep {
    /// The system took the request.
    Done,
    /// This system, or this role, has no such step.
    NotAsked,
    /// The system refused, with the code the call returned; nothing else
    /// is kept.
    Refused(i32),
}

/// What [`raise_loop_thread`] did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Raised {
    /// The scheduler's class for the thread: the quality-of-service class
    /// on macOS. (Windows: not asked yet.)
    pub speed: RaiseStep,
    /// A thread priority inside that class; no system asks for one yet.
    pub priority: RaiseStep,
}

/// A thread's scheduler class as the system reports it; only for comparing
/// two threads.
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThreadClass(isize);

/// A thread's scheduler class as the system reports it; only for comparing
/// two threads.
#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ThreadClass;

/// Asks the system to run the CALLING thread above the default for
/// `role`. Called by each of the loop's threads on itself, first thing.
/// Never fails the caller and logs nothing: the caller logs the value.
/// Systems with nothing to ask return `NotAsked` twice.
#[cfg(target_os = "macos")]
pub fn raise_loop_thread(role: LoopThread) -> Raised {
    macos::raise_loop_thread(role)
}

/// See the macOS arm.
#[cfg(not(target_os = "macos"))]
pub fn raise_loop_thread(_: LoopThread) -> Raised {
    Raised {
        speed: RaiseStep::NotAsked,
        priority: RaiseStep::NotAsked,
    }
}

/// The calling thread's scheduler class as the system reports it, for
/// comparing two threads; it says nothing else. (Tests compare a loop
/// thread with a thread raised for the same role and with a plain one.)
#[cfg(target_os = "macos")]
pub fn current_thread_class() -> ThreadClass {
    macos::current_thread_class()
}

/// See the macOS arm.
#[cfg(not(target_os = "macos"))]
pub fn current_thread_class() -> ThreadClass {
    ThreadClass
}

/// Creates the directory `dir` and its parent when missing, each for the
/// user only (mode 0700 on Unix; plain directories elsewhere), and not
/// recursively: the parent's parent must exist. Called for the update
/// directory, and for the CoreML cache directory and its entry
/// (`coreml_cache`). Something already at either path is accepted here,
/// whatever it is; the caller judges it: [`check_private_dir`] once a file
/// is open in the update directory (ADR-0029), `coreml_cache` before and
/// after it makes its directories. Fails with the system's
/// error when a directory cannot be made, and with `InvalidInput` when
/// `dir` has no last name (`/`, or a path ending in `..`).
#[cfg(unix)]
pub(crate) fn make_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    let (parent, named) = spelled_plainly(dir)?;
    for path in [parent, named.as_path()] {
        match std::fs::DirBuilder::new().mode(0o700).create(path) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// See the Unix arm. Here the two directories are made with the default
/// access of the user's profile they lie in (`%LOCALAPPDATA%`); no mode
/// is set. Windows' download makes its update directory through it.
#[cfg(not(unix))]
pub(crate) fn make_private_dir(dir: &Path) -> io::Result<()> {
    let (parent, named) = spelled_plainly(dir)?;
    for path in [parent, named.as_path()] {
        match std::fs::create_dir(path) {
            Err(error) if error.kind() != io::ErrorKind::AlreadyExists => return Err(error),
            _ => {}
        }
    }
    Ok(())
}

/// `dir`'s parent, and `dir` spelled again as that parent joined with its
/// last name. POSIX resolves a path that ends in a slash (or in `/.`)
/// through a link, so a link at `dir` would pass for its target unless
/// both the creation and the check use the plain spelling. `InvalidInput`
/// when `dir` has no last name or no parent.
fn spelled_plainly(dir: &Path) -> io::Result<(&Path, std::path::PathBuf)> {
    match (dir.parent(), dir.file_name()) {
        (Some(parent), Some(name)) => Ok((parent, parent.join(name))),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a directory without a name",
        )),
    }
}

/// Creates `path` for writing, for the user only (mode 0600 on Unix). It
/// fails when anything is at `path`, a link included (exclusive creation,
/// which does not follow a link), and with the system's error otherwise.
#[cfg(unix)]
pub(crate) fn create_private_file(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// See the Unix arm; no mode is set here: the file takes the access of the
/// directory it is made in, and is still made only where nothing is.
#[cfg(not(unix))]
pub(crate) fn create_private_file(path: &Path) -> io::Result<File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Whether `dir` and its parent are what an update may be written into
/// (ADR-0029), judged against `made`, the open file just created at `part`
/// in `dir`. On Unix: both are real directories (a link is not), `dir` has
/// no group or other bit, the parent no group or other write bit, both
/// are owned by the owner of `made` (the user: this process created it),
/// and `part` names `made` itself (same device and inode). Checked after
/// the file is open, so a directory swapped for a link before the creation
/// and back after it is caught by the file's identity. The check reads
/// modes and owners, not access control lists. `dir` with no last name
/// (`/`, or a path ending in `..`) is `InvalidInput`; any other failure, a
/// metadata read's included, is `PermissionDenied` with a fixed message
/// that names no path.
#[cfg(unix)]
pub(crate) fn check_private_dir(dir: &Path, part: &Path, made: &File) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    let (parent, named) = spelled_plainly(dir)?;
    let refused = || io::Error::new(io::ErrorKind::PermissionDenied, "not a private directory");
    let metadata = |path: &Path| std::fs::symlink_metadata(path).map_err(|_| refused());
    let file = made.metadata().map_err(|_| refused())?;
    let at_part = metadata(part)?;
    let own = metadata(&named)?;
    let parent = metadata(parent)?;
    let real = own.file_type().is_dir() && parent.file_type().is_dir();
    let private = own.permissions().mode() & 0o077 == 0;
    let closed = parent.permissions().mode() & 0o022 == 0;
    let owned = own.uid() == file.uid() && parent.uid() == file.uid();
    let same = at_part.dev() == file.dev() && at_part.ino() == file.ino();
    if real && private && closed && owned && same {
        Ok(())
    } else {
        Err(refused())
    }
}

/// See the Unix arm. Here only that `dir` and its parent are real
/// directories and that `part` is a regular file: no owner, no mode and no
/// file identity are checked (`std` has no stable file id on Windows); the
/// directories lie in the user's own profile, which other users cannot
/// write. Windows' download checks its update directory through it. `dir`
/// with no last name is `InvalidInput`; any other failure is
/// `PermissionDenied`.
#[cfg(not(unix))]
pub(crate) fn check_private_dir(dir: &Path, part: &Path, made: &File) -> io::Result<()> {
    let _ = made;
    let (parent, named) = spelled_plainly(dir)?;
    let is = |path: &Path, dir: bool| {
        std::fs::symlink_metadata(path)
            .is_ok_and(|meta| if dir { meta.is_dir() } else { meta.is_file() })
    };
    if is(&named, true) && is(parent, true) && is(part, false) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "not a private directory",
        ))
    }
}

/// The bundle the update replaces (ADR-0029).
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
const INSTALLED_BUNDLE: &str = "/Applications/Garim.app";

/// Whether `exe`, a canonical path, lies in `/Applications/Garim.app`:
/// a file directly under its `Contents/MacOS` (exactly one more component;
/// a file in a subdirectory of it is not an executable of the bundle),
/// compared component by component, so `/Applications/Garim.app.evil/…` is
/// not it. Pure. A renamed bundle or another folder is not in Applications.
/// The caller passes the canonical path: a path with `..` or a link in it
/// is not resolved here, and the system does not fold the spelling
/// `/System/Volumes/Data/Applications/…` back to `/Applications`, so a
/// Garim started through it is not in Applications.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS sweeps its update directory")
)]
pub(crate) fn in_applications(exe: &Path) -> bool {
    let executables = Path::new(INSTALLED_BUNDLE).join("Contents").join("MacOS");
    exe.strip_prefix(executables).is_ok_and(|rest| {
        let mut parts = rest.components();
        matches!(
            (parts.next(), parts.next()),
            (Some(std::path::Component::Normal(_)), None)
        )
    })
}

/// Whether `a` and `b` lie on one volume (the same device of their
/// metadata, links followed); `None` when either cannot be read, and on
/// every system but Unix.
#[cfg(unix)]
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads the install place")
)]
pub(crate) fn same_volume(a: &Path, b: &Path) -> Option<bool> {
    use std::os::unix::fs::MetadataExt as _;
    let device = |path: &Path| std::fs::metadata(path).ok().map(|meta| meta.dev());
    Some(device(a)? == device(b)?)
}

/// See the Unix arm: `None` here.
#[cfg(not(unix))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "only macOS reads the install place")
)]
pub(crate) fn same_volume(a: &Path, b: &Path) -> Option<bool> {
    let _ = (a, b);
    None
}

/// Whether the system says the user may write `path`, from permissions,
/// the user's groups and access lists (macOS: `NSFileManager`'s
/// `isWritableFileAtPath:`, for the real user and group ids). Not a
/// privacy restriction the system applies only when a change is tried:
/// the install's own rename is still the test. `false` for a path that is
/// missing or not UTF-8, and on every system but macOS.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads the install place")
)]
pub(crate) fn user_may_write(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    return macos::user_may_write(path);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// [`in_applications`], [`same_volume`] and [`user_may_write`] as one
/// value for the bundle `/Applications/Garim.app`. The update directory
/// may not exist yet, so its nearest existing ancestor stands for it: a
/// directory made later under it lies on its volume unless a mount point
/// is put in between, which the install checks again at its rename.
/// Writable means both `/Applications` and the bundle. Reads the file
/// system; call it off the main thread. Tests read [`place_for`] on
/// scratch directories instead, so a host without an installed Garim
/// still tells a wrong implementation apart.
#[cfg_attr(
    not(target_os = "macos"),
    expect(dead_code, reason = "only macOS reads the install place")
)]
pub(crate) fn install_place(exe: &Path, update_dir: &Path) -> crate::updater::conditions::Place {
    place_for(
        Path::new(INSTALLED_BUNDLE),
        Path::new(APPLICATIONS),
        exe,
        update_dir,
    )
}

/// The folder the installed bundle lies in.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads the install place")
)]
const APPLICATIONS: &str = "/Applications";

/// [`install_place`] for a `bundle` in `applications`, so tests can give
/// both as scratch directories; `in_applications` is read from `exe` alone.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads the install place")
)]
fn place_for(
    bundle: &Path,
    applications: &Path,
    exe: &Path,
    update_dir: &Path,
) -> crate::updater::conditions::Place {
    crate::updater::conditions::Place {
        in_applications: in_applications(exe),
        same_volume: nearest_existing(update_dir).and_then(|dir| same_volume(bundle, dir)),
        writable: user_may_write(applications) && user_may_write(bundle),
    }
}

/// `path` or its nearest ancestor that exists; `None` when none does.
#[cfg_attr(
    all(not(target_os = "macos"), not(test)),
    expect(dead_code, reason = "only macOS reads the install place")
)]
fn nearest_existing(path: &Path) -> Option<&Path> {
    path.ancestors()
        .find(|ancestor| !ancestor.as_os_str().is_empty() && ancestor.exists())
}

/// Where this copy is installed, for the update: read from the file system
/// (the executable's canonical path, which resolves each of its
/// components; `exists()` of the update directory and of each ancestor up
/// to the first that exists; the device numbers of that ancestor and of
/// the installed bundle, two stats with links followed; and whether the
/// user may write `/Applications` and the bundle, two write-access
/// questions that open and change nothing: [`install_place`]). ADR-0029
/// asks that writability be read before a download; in the signed host it
/// answers without a prompt. `None` on every system but macOS, and when the
/// executable or the cache directory is not known. Logs the three answers
/// once. Call it off the main thread.
pub(crate) fn place_of_this_copy() -> Option<Place> {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .ok()?;
        let dir = update_dir::update_dir()?;
        let place = install_place(&exe, &dir);
        tracing::info!(
            in_applications = place.in_applications,
            same_volume = ?place.same_volume,
            writable = place.writable,
            "the install place was read"
        );
        Some(place)
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// Whether `exe` lies under `root`, both canonical paths the caller has
/// already resolved: every component of `root` begins `exe`, compared
/// without regard to ASCII case (Windows' file names), and `exe` has at
/// least one component more, so `root` itself is not under it and a
/// sibling whose name merely begins alike (`Program Files (x86)`) is not
/// either. Pure. Two spellings of one place (a verbatim `\\?\C:\…` and a
/// plain `C:\…`) are not taken as the same: the caller canonicalises both,
/// and a mix answers "not under", which offers no install.
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "only Windows reads where it is installed")
)]
pub(crate) fn lies_under(exe: &Path, root: &Path) -> bool {
    let mut exe_parts = exe.components();
    let mut root_parts = root.components().peekable();
    if root_parts.peek().is_none() {
        return false;
    }
    for root_part in root_parts {
        match exe_parts.next() {
            Some(part) if part.as_os_str().eq_ignore_ascii_case(root_part.as_os_str()) => {}
            _ => return false,
        }
    }
    exe_parts.next().is_some()
}

/// Whether this copy runs from where the installer puts it, on `system`.
/// Windows: whether the executable's canonical path lies under the
/// canonical Program Files folder ([`lies_under`]), the folder read from
/// the registry; `None` when either cannot be read, and when asked for
/// Windows on another system. macOS and Linux: `Some(false)` (macOS's own
/// rows are `place_of_this_copy`'s). Reads the file system and the
/// registry; opens and changes nothing. The folder is read in the
/// registry's 64-bit view, whose flag exists from Windows 7 on; where that
/// read fails the answer is `None` ("not known"), and no install is
/// offered.
pub fn installed_place(system: System) -> Option<bool> {
    match system {
        System::Windows => windows_installed_place(),
        System::Macos | System::Linux => Some(false),
    }
}

#[cfg(windows)]
fn windows_installed_place() -> Option<bool> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .ok()?;
    let root = std::fs::canonicalize(windows::program_files_dir()?).ok()?;
    Some(lies_under(&exe, &root))
}

#[cfg(not(windows))]
fn windows_installed_place() -> Option<bool> {
    None
}

/// The start of every update event's name: the session's namespace
/// (another session's Garim is never reached) and Garim's identifier.
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "only Windows makes an update event")
)]
const UPDATE_EVENT_PREFIX: &str = r"Local\me.netwalk.garim.update-";

/// A fresh update event's name: [`UPDATE_EVENT_PREFIX`] and 32 lower-case
/// hexadecimal digits from two fresh `RandomState` hashers (the standard
/// library seeds them from the system's randomness), so that another
/// program cannot make the event first and hold it. A taken name is
/// refused in any case.
#[cfg_attr(
    all(not(windows), not(test)),
    expect(dead_code, reason = "only Windows makes an update event")
)]
fn update_event_name() -> String {
    use std::hash::{BuildHasher, Hasher};
    let draw = || {
        std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish()
    };
    format!("{UPDATE_EVENT_PREFIX}{:016x}{:016x}", draw(), draw())
}

/// The event Setup sets once Windows' prompt was answered and its own
/// checks passed: the sign that Garim may close for the install. While it
/// lives, a thread "garim-update-event" waits on it; dropping it stops
/// that thread, waits for it, and frees the name.
pub struct UpdateEvent {
    name: String,
    #[cfg(windows)]
    _watch: windows::UpdateWatch,
}

impl UpdateEvent {
    /// The event's name, to be handed to Setup.
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// Makes a new update event under a fresh name and starts its thread,
/// which calls `on_signal` at most once, when the event is set (a panic of
/// it is caught and logged). The callback should only hand the signal on.
///
/// # Errors
///
/// [`io::ErrorKind::AlreadyExists`] when the name is held by any object;
/// another error when the event, its stop or its thread cannot be made;
/// [`io::ErrorKind::Unsupported`] on every system but Windows.
pub fn make_update_event(on_signal: Box<dyn Fn() + Send>) -> io::Result<UpdateEvent> {
    #[cfg(windows)]
    {
        let name = update_event_name();
        let watch = windows::update_event(&name, on_signal)?;
        Ok(UpdateEvent {
            name,
            _watch: watch,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = on_signal;
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// The switches that make Setup run without its own pages, boxes or
/// restart. Setup also accepts `/VERYSILENT` in place of `/SILENT` (no
/// progress window either); which to pass is the host's choice, and a
/// pressed install shows its progress.
pub const SETUP_QUIET: [&str; 3] = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"];

/// A started Setup.
pub struct SetupRun {
    #[cfg(windows)]
    child: std::process::Child,
    #[cfg(not(windows))]
    _not_built: (),
}

impl SetupRun {
    /// Waits for Setup to end: its exit code, `None` when it has none.
    ///
    /// # Errors
    ///
    /// The system's error when the wait fails.
    pub fn wait(self) -> io::Result<Option<i32>> {
        #[cfg(windows)]
        {
            let mut child = self.child;
            child.wait().map(|status| status.code())
        }
        #[cfg(not(windows))]
        {
            let _ = self;
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    }
}

/// Starts the Setup at `path`, whose bytes `file` holds open
/// ([`open_held`]) so they cannot change between the hash and the start,
/// with [`SETUP_QUIET`], `/GARIMUPDATE=<event>` and `/GARIMHOST=<host_pid>`,
/// each one argument, in that order; the system's default error mode (not
/// this process's), no standard handles, and the system directory as its
/// working directory when the environment names it.
///
/// The caller must not run Setup inside a job object that ends its
/// processes when the host exits: Setup outlives the host by design (its
/// first process starts Garim again after the install).
///
/// # Errors
///
/// The system's error when Setup cannot be started;
/// [`io::ErrorKind::Unsupported`] on every system but Windows.
pub fn start_setup(file: &File, path: &Path, event: &str, host_pid: u32) -> io::Result<SetupRun> {
    let _ = file;
    #[cfg(windows)]
    {
        let child = windows::setup_command(path, event, host_pid).spawn()?;
        Ok(SetupRun { child })
    }
    #[cfg(not(windows))]
    {
        let _ = (path, event, host_pid);
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// Why [`open_held`] could not open a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenHeld {
    /// The file is not there.
    Gone,
    /// Another program has it open (Windows' sharing or lock violation):
    /// a later try may succeed.
    Busy,
    /// Any other error, one a later try would likely meet again.
    Other,
}

/// Opens `path` for reading so that, on Windows, no other program may
/// write, replace or remove it while the handle lives (only reading is
/// shared); elsewhere a plain read-open.
///
/// # Errors
///
/// The system's error, classed: [`OpenHeld::Gone`] for a missing file,
/// [`OpenHeld::Busy`] for a sharing or lock violation (Windows only),
/// [`OpenHeld::Other`] for anything else.
pub fn open_held(path: &Path) -> Result<File, OpenHeld> {
    #[cfg(windows)]
    let opened = {
        use std::os::windows::fs::OpenOptionsExt as _;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ)
            .open(path)
    };
    #[cfg(not(windows))]
    let opened = File::open(path);
    opened.map_err(|error| open_held_class(&error))
}

/// [`open_held`]'s classing of `error`. Windows' `ERROR_SHARING_VIOLATION`
/// (32) and `ERROR_LOCK_VIOLATION` (33) are `Busy` there only.
fn open_held_class(error: &io::Error) -> OpenHeld {
    if error.kind() == io::ErrorKind::NotFound {
        OpenHeld::Gone
    } else if cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)) {
        OpenHeld::Busy
    } else {
        OpenHeld::Other
    }
}

/// Whether, on `system`, this build may install an update itself: macOS
/// on Apple silicon (ADR-0029). An x86-64 build, under Rosetta too, is
/// not offered.
pub(crate) fn update_offered(system: System) -> bool {
    matches!(system, System::Macos) && cfg!(target_arch = "aarch64")
}

/// The product's check of an unpacked or installed update bundle `app`
/// against `expected` (ADR-0029): on macOS `update_bundle`'s check with
/// the real signature check (`macos::check_bundle_at`), the running
/// system's version (`macos::system_version()`), this process's
/// architecture (an architecture Garim does not build for is
/// [`BundleRefusal::Architecture`]) and the system's tools; on every other
/// system [`BundleRefusal::Signature`] (there is no check to run, and
/// nothing installs there). Blocks while the tools and the signature check
/// run: call it off the window's thread. Writes, removes and logs nothing.
pub(crate) fn check_update_bundle_at(
    app: &Path,
    expected: &UpdateExpected<'_>,
) -> Result<(), BundleRefusal> {
    #[cfg(target_os = "macos")]
    {
        let wanted =
            update_bundle::running(std::env::consts::ARCH).ok_or(BundleRefusal::Architecture)?;
        update_bundle::check_update_bundle(
            app,
            expected,
            (macos::system_version(), wanted),
            &mut update_unpack::SystemTools,
            &macos::check_bundle_at,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, expected);
        Err(BundleRefusal::Signature)
    }
}

/// The product's swap of `/Applications/Garim.app` for
/// `<update_dir>/new/Garim.app` (ADR-0029, R3): on macOS `update_swap`'s
/// swap with the real rename and [`check_update_bundle_at`] against
/// `expected` as the check in place; on every other system
/// `Swapped::NothingMoved` with `Place` before anything is looked at
/// (nothing installs there). Blocks while the check runs: call it off the
/// window's thread. Logs nothing; the outcome carries no path.
pub(crate) fn swap_update_bundle(update_dir: &Path, expected: &UpdateExpected<'_>) -> Swapped {
    #[cfg(target_os = "macos")]
    {
        update_swap::swap(
            Path::new(INSTALLED_BUNDLE),
            update_dir,
            &|app| check_update_bundle_at(app, expected),
            &mut update_swap::SystemRename,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (update_dir, expected);
        Swapped::NothingMoved(update_swap::Unmoved::Place)
    }
}

/// The product's unpack of `zip` into `<update_dir>/new` (ADR-0029, R3):
/// on macOS `update_unpack`'s unpack with the system's tools, under its
/// contract (both paths absolute; something already at `new` is
/// [`UnpackError::Place`] and is left; after `new` was made any error
/// removes `new` and `zip`); on every other system [`UnpackError::Place`]
/// before anything is made or run (nothing installs there). Blocks until
/// the tools end, and nothing ends them early: call it off the window's
/// thread. Logs nothing.
pub(crate) fn unpack_update_at(zip: &Path, update_dir: &Path) -> Result<PathBuf, UnpackError> {
    #[cfg(target_os = "macos")]
    {
        update_unpack::unpack_update(zip, update_dir, &mut update_unpack::SystemTools)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (zip, update_dir);
        Err(UnpackError::Place)
    }
}

/// Removes `<update_dir>/new` and everything in it (`remove_tree`), the
/// tree an unpack made; whether it is gone. Nothing standing at `new` is
/// a clean answer, `true`: there is nothing to discard. Logs nothing.
pub(crate) fn discard_unpacked(update_dir: &Path) -> bool {
    let new = update_dir.join("new");
    match std::fs::symlink_metadata(&new) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        _ => update_dir::remove_tree(&new),
    }
}

/// The entry of the update bundle's check, on a scratch directory of each
/// test's own under the temporary directory.
#[cfg(test)]
mod update_bundle_tests {
    use super::*;
    use crate::updater::{SelfVerdict, Team, Version};

    /// The entry's verdict on `app` for a made-up team and version.
    fn entry_on(app: &Path) -> Result<(), BundleRefusal> {
        let verdict = SelfVerdict::Passed {
            team: Team::parse("ABCDE12345").unwrap(),
        };
        let version = Version::parse("1.2.3").unwrap();
        let expected = UpdateExpected::held(&verdict, &version).unwrap();
        check_update_bundle_at(app, &expected)
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_entry_refuses_where_no_check_exists() {
        let scratch = crate::instance::tests::Scratch::new("entry-elsewhere");
        let app = scratch.dir().join("Garim.app");
        assert_eq!(entry_on(&app), Err(BundleRefusal::Signature));
    }

    /// The real signature check returns at once on an unsigned directory,
    /// without the network (its flags say so).
    #[cfg(target_os = "macos")]
    #[test]
    fn the_entry_refuses_a_bundle_that_is_not_signed() {
        let scratch = crate::instance::tests::Scratch::new("entry-unsigned");
        let app = scratch.dir().join("Garim.app");
        std::fs::create_dir_all(app.join("Contents").join("MacOS")).unwrap();
        assert_eq!(entry_on(&app), Err(BundleRefusal::Signature));
    }

    /// The macOS arm's code lines, from the entry's signature to the other
    /// arm's attribute, comment lines skipped, in `text`, which is read by
    /// lines after CRLF is turned into LF (a Windows checkout has CRLF).
    fn macos_arm(text: &str) -> Vec<String> {
        let text = text.replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|line| line.starts_with("pub(crate) fn check_update_bundle_at("))
            .expect("the entry");
        let end = start
            + lines[start..]
                .iter()
                .position(|line| line.trim() == "#[cfg(not(target_os = \"macos\"))]")
                .expect("the other arm");
        lines[start..end]
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.starts_with("//"))
            .map(str::to_owned)
            .collect()
    }

    /// What no behaviour test can tell on a machine without a signed
    /// Garim: that the product hands the check the running system's
    /// version and the real signature check, not a constant or a stand-in.
    /// The file is read in both line endings, each through the same
    /// reading, as the update scan's tests feed it CRLF forms.
    #[test]
    fn the_entry_hands_the_real_system_version_and_signature_check_to_the_check() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform/mod.rs");
        let lf = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for text in [lf, crlf] {
            let arm = macos_arm(&text);
            for name in ["macos::system_version()", "macos::check_bundle_at"] {
                assert!(arm.iter().any(|line| line.contains(name)), "{name}");
            }
        }
    }
}

/// The update's install place, on a scratch directory of each test's own
/// under the temporary directory.
#[cfg(test)]
mod install_place_tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::instance::tests::Scratch;

    #[test]
    fn the_installed_bundle_lies_in_the_applications_folder() {
        assert_eq!(Path::new(APPLICATIONS), Path::new("/Applications"));
        assert_eq!(
            Path::new(INSTALLED_BUNDLE),
            Path::new("/Applications/Garim.app")
        );
        assert_eq!(
            Path::new(INSTALLED_BUNDLE).parent(),
            Some(Path::new(APPLICATIONS))
        );
    }

    #[test]
    fn the_real_layout_is_in_applications() {
        let exe = Path::new("/Applications/Garim.app/Contents/MacOS/garim-app");
        assert!(in_applications(exe));
    }

    #[test]
    fn look_alikes_other_folders_and_the_bundle_itself_are_not() {
        for exe in [
            "/Applications/Garim.app.evil/Contents/MacOS/garim-app",
            "/Applications/Garim.apps/Contents/MacOS/garim-app",
            "/Applications/Other.app/Contents/MacOS/garim-app",
            "/Users/someone/Applications/Garim.app/Contents/MacOS/garim-app",
            "/Volumes/Garim/Garim.app/Contents/MacOS/garim-app",
            "/Applications/Garim.app/Contents/garim-app",
            "Applications/Garim.app/Contents/MacOS/garim-app",
            "/Applications/Garim.app/Contents/MacOS",
            "/Applications/Garim.app",
            "",
        ] {
            assert!(!in_applications(Path::new(exe)), "{exe}");
        }
    }

    /// Every copy the window tells that it cannot update itself: one in a
    /// folder of Applications, a renamed one, one on the opened disk image,
    /// one in a home Applications, a translocated one, one started through
    /// the data volume's spelling, a link at `/Applications/Garim.app`
    /// (passed as its canonical path, elsewhere) and a bare executable.
    #[test]
    fn every_copy_that_cannot_update_itself_is_not_in_applications() {
        for exe in [
            "/Applications/Utilities/Garim.app/Contents/MacOS/garim-app",
            "/Applications/Garim 2.app/Contents/MacOS/garim-app",
            "/Volumes/Garim/Garim.app/Contents/MacOS/garim-app",
            "/Users/someone/Applications/Garim.app/Contents/MacOS/garim-app",
            "/private/var/folders/ab/xyz/T/AppTranslocation/0A1B2C3D-4E5F/d/Garim.app/Contents/MacOS/garim-app",
            "/System/Volumes/Data/Applications/Garim.app/Contents/MacOS/garim-app",
            "/Users/someone/Downloads/Garim.app/Contents/MacOS/garim-app",
            "/Users/someone/garim/target/debug/garim-app",
        ] {
            assert!(!in_applications(Path::new(exe)), "{exe}");
        }
        let installed = "/Applications/Garim.app/Contents/MacOS/garim-app";
        assert!(in_applications(Path::new(installed)));
    }

    /// A made scratch directory and a file in it.
    fn dir_and_file(name: &str) -> (Scratch, PathBuf, PathBuf) {
        let scratch = Scratch::new(name);
        let dir = scratch.dir();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("file");
        fs::write(&file, b"").unwrap();
        (scratch, dir, file)
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_and_a_file_in_it_are_on_one_volume() {
        let (_scratch, dir, file) = dir_and_file("same-volume");
        assert_eq!(same_volume(&dir, &dir), Some(true));
        assert_eq!(same_volume(&dir, &file), Some(true));
    }

    /// `/dev` is a file system of its own on macOS and Linux.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_device_directory_is_another_volume() {
        let (_scratch, dir, _file) = dir_and_file("other-volume");
        assert_eq!(same_volume(&dir, Path::new("/dev")), Some(false));
    }

    #[test]
    fn a_missing_path_has_no_volume_answer() {
        let (_scratch, dir, _file) = dir_and_file("missing-volume");
        let missing = dir.join("missing");
        assert_eq!(same_volume(&dir, &missing), None);
        assert_eq!(same_volume(&missing, &dir), None);
    }

    #[cfg(not(unix))]
    #[test]
    fn no_volume_is_read_off_unix() {
        let (_scratch, dir, file) = dir_and_file("no-volume");
        assert_eq!(same_volume(&dir, &file), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_user_may_write_a_scratch_directory() {
        let (_scratch, dir, _file) = dir_and_file("writable");
        assert!(user_may_write(&dir));
    }

    /// Does not hold for root, whom the system lets write anything.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_directory_at_mode_0500_is_not_writable() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_scratch, dir, _file) = dir_and_file("read-only");
        let closed = dir.join("closed");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o500)).unwrap();
        let writable = user_may_write(&closed);
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!writable);
    }

    #[test]
    fn a_missing_path_is_not_writable() {
        let (_scratch, dir, _file) = dir_and_file("missing-writable");
        assert!(!user_may_write(&dir.join("missing")));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn nothing_is_writable_off_macos() {
        let (_scratch, dir, _file) = dir_and_file("not-asked");
        assert!(!user_may_write(&dir));
    }

    #[test]
    fn the_nearest_existing_ancestor_stands_for_a_missing_directory() {
        let (_scratch, dir, file) = dir_and_file("ancestor");
        let deep = dir.join("cache").join("update");
        assert_eq!(nearest_existing(&deep), Some(dir.as_path()));
        assert_eq!(nearest_existing(&dir), Some(dir.as_path()));
        assert_eq!(nearest_existing(&file), Some(file.as_path()));
        assert_eq!(nearest_existing(Path::new("")), None);
    }

    /// A scratch "Applications" folder with a "bundle" directory in it.
    fn applications_and_bundle(name: &str) -> (Scratch, PathBuf, PathBuf, PathBuf) {
        let (scratch, dir, file) = dir_and_file(name);
        let applications = dir.join("Applications");
        let bundle = applications.join("Garim.app");
        fs::create_dir_all(&bundle).unwrap();
        (scratch, applications, bundle, file)
    }

    /// The update directory and its parent do not exist yet: the scratch
    /// directory above them stands for them, on the bundle's volume.
    #[cfg(unix)]
    #[test]
    fn the_place_reads_the_nearest_existing_ancestor_of_a_missing_update_dir() {
        let (_scratch, applications, bundle, file) = applications_and_bundle("place-volume");
        let update_dir = applications.join("cache").join("update");
        let place = place_for(&bundle, &applications, &file, &update_dir);
        assert_eq!(place.same_volume, Some(true));
    }

    /// Does not hold for root, whom the system lets write anything.
    #[cfg(target_os = "macos")]
    #[test]
    fn writable_needs_both_the_applications_folder_and_the_bundle() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_scratch, applications, bundle, file) = applications_and_bundle("place-writable");
        let writable_with = |closed: &Path| {
            fs::set_permissions(closed, fs::Permissions::from_mode(0o500)).unwrap();
            let place = place_for(&bundle, &applications, &file, &applications);
            fs::set_permissions(closed, fs::Permissions::from_mode(0o700)).unwrap();
            place.writable
        };
        assert!(place_for(&bundle, &applications, &file, &applications).writable);
        assert!(!writable_with(&applications), "applications closed");
        assert!(!writable_with(&bundle), "bundle closed");
    }

    /// No test may call `place_of_this_copy` (it reads the real executable
    /// and cache directory), so its macOS branch is read from the source in
    /// both line endings: it builds the place through `install_place`, which
    /// asks the writability, never with a literal `writable: false`, and its
    /// log line carries the answer.
    #[test]
    fn the_place_is_read_with_its_writability() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform/mod.rs");
        let lf = fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        for text in [lf.clone(), lf.replace('\n', "\r\n")] {
            let text = text.replace("\r\n", "\n");
            let head = concat!("pub(crate) fn place_of_", "this_copy() -> Option<Place> {");
            let body: Vec<&str> = text
                .lines()
                .skip_while(|line| *line != head)
                .take_while(|line| *line != "}")
                .collect();
            let body: String = body
                .concat()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            assert!(
                body.contains(concat!("install_", "place(&exe,&dir)")),
                "{body}"
            );
            assert!(!body.contains(concat!("writable:", "false")), "{body}");
            assert!(body.contains("writable=place.writable"), "{body}");
        }
    }

    #[test]
    fn in_applications_is_read_from_the_executable() {
        let (_scratch, applications, bundle, file) = applications_and_bundle("place-exe");
        let installed = Path::new("/Applications/Garim.app/Contents/MacOS/garim-app");
        let place = |exe: &Path| place_for(&bundle, &applications, exe, &applications);
        assert!(place(installed).in_applications);
        assert!(!place(&file).in_applications);
    }

    #[test]
    fn a_path_below_a_subdirectory_of_macos_is_not_in_applications() {
        let exe = Path::new("/Applications/Garim.app/Contents/MacOS/sub/x");
        assert!(!in_applications(exe));
    }

    /// The system does not fold this spelling back to `/Applications`.
    #[test]
    fn the_data_volume_spelling_is_not_in_applications() {
        let exe = Path::new("/System/Volumes/Data/Applications/Garim.app/Contents/MacOS/Garim");
        assert!(!in_applications(exe));
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn on_apple_silicon_only_macos_is_offered_the_update() {
        for (system, on) in [
            (System::Macos, true),
            (System::Windows, false),
            (System::Linux, false),
        ] {
            assert_eq!(update_offered(system), on, "{system:?}");
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    #[test]
    fn on_any_other_architecture_no_system_is_offered_the_update() {
        for system in [System::Macos, System::Windows, System::Linux] {
            assert!(!update_offered(system), "{system:?}");
        }
    }
}

/// The update directory's three functions, on a scratch directory of each
/// test's own under the temporary directory.
#[cfg(test)]
mod private_dir_tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::instance::tests::Scratch;

    /// A scratch root that exists, and the update directory two levels
    /// below it, which does not.
    fn root_and_dir(name: &str) -> (Scratch, PathBuf, PathBuf) {
        let scratch = Scratch::new(name);
        let root = scratch.dir();
        fs::create_dir_all(&root).unwrap();
        let dir = root.join("cache").join("update");
        (scratch, root, dir)
    }

    #[test]
    fn what_make_and_create_produce_passes_the_check() {
        let (_scratch, _root, dir) = root_and_dir("passes");
        make_private_dir(&dir).unwrap();
        make_private_dir(&dir).unwrap();
        let part = dir.join("x.zip.part");
        let made = create_private_file(&part).unwrap();
        check_private_dir(&dir, &part, &made).unwrap();
    }

    #[test]
    fn a_file_where_the_directory_should_be_is_refused() {
        let (_scratch, root, dir) = root_and_dir("file-for-dir");
        make_private_dir(&dir).unwrap();
        fs::remove_dir(&dir).unwrap();
        fs::write(&dir, b"").unwrap();
        let part = dir.join("x.zip.part");
        assert!(create_private_file(&part).is_err());
        let elsewhere = root.join("x.zip.part");
        let made = create_private_file(&elsewhere).unwrap();
        assert!(check_private_dir(&dir, &part, &made).is_err());
    }

    #[test]
    fn a_directory_without_a_name_is_refused() {
        let (_scratch, root, _dir) = root_and_dir("no-name");
        let part = root.join("x.zip.part");
        let made = create_private_file(&part).unwrap();
        let invalid = |result: io::Result<()>| matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidInput);
        for dir in [PathBuf::from("/"), root.join("cache").join("..")] {
            assert!(invalid(make_private_dir(&dir)), "{}", dir.display());
            assert!(
                invalid(check_private_dir(&dir, &part, &made)),
                "{}",
                dir.display()
            );
        }
        assert!(!root.join("cache").exists());
    }

    #[cfg(unix)]
    mod unix {
        use std::fs;
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        use std::path::PathBuf;

        use super::super::*;
        use super::root_and_dir;

        fn mode(path: &Path) -> u32 {
            fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
        }

        fn set_mode(path: &Path, mode: u32) {
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        }

        fn refused(result: io::Result<()>) -> bool {
            matches!(result, Err(error) if error.kind() == io::ErrorKind::PermissionDenied)
        }

        #[test]
        fn make_private_dir_makes_both_for_the_user_only() {
            let (_scratch, _root, dir) = root_and_dir("modes");
            make_private_dir(&dir).unwrap();
            assert_eq!(mode(&dir), 0o700);
            assert_eq!(mode(dir.parent().unwrap()), 0o700);
        }

        #[test]
        fn a_directory_that_is_a_link_is_refused() {
            let (_scratch, root, dir) = root_and_dir("dir-link");
            let other = root.join("other").join("update");
            make_private_dir(&other).unwrap();
            make_private_dir(&dir).unwrap();
            fs::remove_dir(&dir).unwrap();
            symlink(&other, &dir).unwrap();
            let part = dir.join("x.zip.part");
            let made = create_private_file(&part).unwrap();
            assert!(refused(check_private_dir(&dir, &part, &made)));
        }

        /// POSIX resolves a path that ends in a slash, or in `/.`, through
        /// a link, so such a spelling must not let a link pass as the
        /// directory.
        #[test]
        fn a_directory_link_named_with_a_trailing_slash_is_refused() {
            let (_scratch, root, dir) = root_and_dir("trailing-slash");
            let real = root.join("real");
            make_private_dir(&real.join("update")).unwrap();
            make_private_dir(&dir).unwrap();
            fs::remove_dir(&dir).unwrap();
            symlink(real.join("update"), &dir).unwrap();
            let spelled = [
                PathBuf::from(format!("{}/", dir.display())),
                PathBuf::from(format!("{}/.", dir.display())),
            ];
            for (at, dir) in spelled.iter().enumerate() {
                let _ = make_private_dir(dir);
                let part = dir.join(format!("x{at}.zip.part"));
                let made = create_private_file(&part).unwrap();
                assert!(refused(check_private_dir(dir, &part, &made)), "{dir:?}");
            }
        }

        #[test]
        fn a_parent_that_is_a_link_is_refused() {
            let (_scratch, root, dir) = root_and_dir("parent-link");
            let real = root.join("real").join("update");
            make_private_dir(&real).unwrap();
            symlink(root.join("real"), dir.parent().unwrap()).unwrap();
            let part = dir.join("x.zip.part");
            let made = create_private_file(&part).unwrap();
            assert!(refused(check_private_dir(&dir, &part, &made)));
        }

        #[test]
        fn a_directory_open_to_others_is_refused() {
            let (_scratch, _root, dir) = root_and_dir("dir-open");
            make_private_dir(&dir).unwrap();
            set_mode(&dir, 0o755);
            let part = dir.join("x.zip.part");
            let made = create_private_file(&part).unwrap();
            assert!(refused(check_private_dir(&dir, &part, &made)));
        }

        #[test]
        fn a_parent_writable_by_others_is_refused() {
            let (_scratch, _root, dir) = root_and_dir("parent-open");
            make_private_dir(&dir).unwrap();
            let part = dir.join("x.zip.part");
            let made = create_private_file(&part).unwrap();
            let parent = dir.parent().unwrap();
            set_mode(parent, 0o777);
            assert!(refused(check_private_dir(&dir, &part, &made)));
            set_mode(parent, 0o755);
            check_private_dir(&dir, &part, &made).unwrap();
        }

        #[test]
        fn create_private_file_refuses_what_is_there() {
            let (_scratch, root, dir) = root_and_dir("create");
            make_private_dir(&dir).unwrap();
            let fresh = dir.join("fresh.zip.part");
            drop(create_private_file(&fresh).unwrap());
            assert_eq!(mode(&fresh), 0o600);
            assert!(create_private_file(&fresh).is_err());
            let target = root.join("target");
            fs::write(&target, b"theirs").unwrap();
            let linked = dir.join("linked.zip.part");
            symlink(&target, &linked).unwrap();
            assert!(create_private_file(&linked).is_err());
            let dangling = dir.join("dangling.zip.part");
            symlink(root.join("nothing"), &dangling).unwrap();
            assert!(create_private_file(&dangling).is_err());
            assert!(!root.join("nothing").exists());
            assert_eq!(fs::read(&target).unwrap(), b"theirs");
        }

        #[test]
        fn a_file_not_at_the_checked_path_is_refused() {
            let (_scratch, root, dir) = root_and_dir("identity");
            make_private_dir(&dir).unwrap();
            let other = root.join("other").join("update");
            make_private_dir(&other).unwrap();
            let part = dir.join("x.zip.part");
            let made_elsewhere = create_private_file(&other.join("x.zip.part")).unwrap();
            assert!(refused(check_private_dir(&dir, &part, &made_elsewhere)));
            fs::write(&part, b"not this call's").unwrap();
            assert!(refused(check_private_dir(&dir, &part, &made_elsewhere)));
            assert_eq!(fs::read(&part).unwrap(), b"not this call's");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The installed bundle's executable is in; every other place, spelling
    /// or a path that could not be learned is out. The paths are compared,
    /// never looked up.
    #[test]
    fn only_a_program_in_the_installed_bundle_runs_installed() {
        let at = |path: &str| runs_installed(Ok(std::path::PathBuf::from(path)));
        assert!(at("/Applications/Garim.app/Contents/MacOS/Garim"));
        for other in [
            "/Users/someone/Downloads/Garim.app/Contents/MacOS/Garim",
            "/Users/someone/Applications/Garim.app/Contents/MacOS/Garim",
            "/System/Volumes/Data/Applications/Garim.app/Contents/MacOS/Garim",
            "/Applications/garim.app/Contents/MacOS/Garim",
            "/Applications/GARIM.APP/Contents/MacOS/Garim",
        ] {
            assert!(!at(other), "{other}");
        }
        let unknown = io::Error::new(io::ErrorKind::NotFound, "no executable");
        assert!(!runs_installed(Err(unknown)));
    }

    /// The gate gives the directory only when both halves hold.
    #[test]
    fn nothing_is_swept_unless_installed_and_a_cache_directory_is_known() {
        let installed = || {
            Ok(std::path::PathBuf::from(
                "/Applications/Garim.app/Contents/MacOS/Garim",
            ))
        };
        let elsewhere = || {
            Ok(std::path::PathBuf::from(
                "/tmp/Garim.app/Contents/MacOS/Garim",
            ))
        };
        let dir = || Some(std::path::PathBuf::from("/nowhere/update"));
        assert_eq!(dir_to_sweep(installed(), dir()), dir());
        assert_eq!(dir_to_sweep(elsewhere(), dir()), None);
        assert_eq!(dir_to_sweep(installed(), None), None);
        assert_eq!(dir_to_sweep(elsewhere(), None), None);
        let failed = Err(io::Error::new(io::ErrorKind::NotFound, "no executable"));
        assert_eq!(dir_to_sweep(failed, dir()), None);
    }

    /// A stand-in for the update directory, `<scratch>/caches/<id>/update`,
    /// with the modes the sweep asks for, and a sibling directory beside it
    /// holding one file.
    fn sweep_stand_in(
        scratch: &crate::instance::tests::Scratch,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let caches = scratch.dir().join("caches");
        let id = caches.join("me.netwalk.garim");
        let dir = id.join("update");
        let sibling = id.join("coreml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&sibling).unwrap();
        std::fs::write(sibling.join("model.bin"), b"kept").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let set = |path: &Path, mode: u32| {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            set(&caches, 0o755);
            set(&id, 0o700);
            set(&dir, 0o700);
        }
        (dir, sibling)
    }

    /// Distinct counts, so that swapped fields fail; no entry's name and no
    /// part of the scratch path in the one line.
    #[cfg(unix)]
    #[test]
    fn a_sweep_logs_its_counts_and_no_name() {
        let scratch = crate::instance::tests::Scratch::new("sweep-log");
        let (dir, sibling) = sweep_stand_in(&scratch);
        std::fs::create_dir(dir.join("old")).unwrap();
        std::fs::write(dir.join("old").join("inner.bin"), b"a").unwrap();
        std::fs::write(dir.join("new"), b"b").unwrap();
        std::fs::create_dir(dir.join("x.zip")).unwrap();
        for foreign in ["notes.txt", "Photos", "y.ZIP"] {
            std::fs::write(dir.join(foreign), b"c").unwrap();
        }
        let text = crate::test_log::captured(|| {
            sweep_and_log(&dir);
        });
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1, "{text}");
        let line = lines[0];
        assert!(line.contains(" INFO "), "{line}");
        for field in ["removed=2", "stuck=1", "foreign=3"] {
            assert!(line.contains(field), "{field}: {line}");
        }
        for name in [
            "old",
            "inner.bin",
            "new",
            "x.zip",
            "notes.txt",
            "Photos",
            "y.ZIP",
        ] {
            assert!(!line.contains(name), "{name}: {line}");
        }
        let root = scratch.dir();
        let root = root.to_string_lossy();
        assert!(!line.contains(root.as_ref()), "{line}");
        assert!(!line.contains("garim-instance-test"), "{line}");
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["Photos", "notes.txt", "x.zip", "y.ZIP"]);
        assert_eq!(std::fs::read(sibling.join("model.bin")).unwrap(), b"kept");
    }

    /// A link in the update directory's place: one warning, no path, and
    /// what the link points to is untouched.
    #[cfg(unix)]
    #[test]
    fn a_refused_directory_logs_one_warning() {
        let scratch = crate::instance::tests::Scratch::new("sweep-refused");
        let (dir, sibling) = sweep_stand_in(&scratch);
        std::fs::remove_dir(&dir).unwrap();
        std::fs::create_dir(sibling.join("old")).unwrap();
        std::os::unix::fs::symlink(&sibling, &dir).unwrap();
        let text = crate::test_log::captured(|| {
            sweep_and_log(&dir);
        });
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1, "{text}");
        assert!(lines[0].contains(" WARN "), "{text}");
        assert!(lines[0].contains("update directory not swept"), "{text}");
        assert!(!lines[0].contains("garim-instance-test"), "{text}");
        assert!(sibling.join("old").is_dir());
    }

    /// The macOS branch of the sweep's entry in `text`: from the entry's
    /// `#[cfg(target_os = "macos")]` line to its other branch's attribute,
    /// comment lines skipped and all whitespace removed, read by lines after
    /// CRLF is turned into LF.
    fn sweep_entry_macos_branch(text: &str) -> String {
        let text = text.replace("\r\n", "\n");
        let entry = concat!("pub fn clear_update_", "leftovers(");
        let lines: Vec<&str> = text
            .lines()
            .skip_while(|line| !line.starts_with(entry))
            .skip_while(|line| line.trim() != "#[cfg(target_os = \"macos\")]")
            .take_while(|line| line.trim() != "#[cfg(not(target_os = \"macos\"))]")
            .filter(|line| !line.trim().starts_with("//"))
            .collect();
        lines
            .concat()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    /// What the branch must hold, or the first thing it lacks: the gate
    /// decides the directory and the call to the directory's name stands
    /// inside it; the sweep with its log is handed to `start_sweep` (which
    /// wraps it in `catch_unwind` and logs a failed start: tested by
    /// behaviour), with one named thread's builder as its spawn.
    fn sweep_entry_problem(branch: &str) -> Option<&'static str> {
        let gate = concat!("letSome(dir)=dir_to_", "sweep(");
        let named = concat!("update_", "dir(");
        let run = concat!("sweep_and_", "log(&dir)");
        let started = concat!("start_", "sweep(move||sweep_and_", "log(&dir)");
        let builder = concat!("thread::Builder", "::new()");
        let name = concat!(".name(\"garim-update-", "sweep\"");
        let count = |needle: &str| branch.matches(needle).count();
        let at = |needle: &str| branch.find(needle);
        let checks = [
            (count(gate) == 1, "the gate, once"),
            (count(named) == 1, "the directory's name, once"),
            (
                at(gate) < at(named) && at(named) < at("else"),
                "the name inside the gate",
            ),
            (count(run) == 1, "the sweep with its log, once"),
            (count(started) == 1, "through start_sweep"),
            // The gate's and `start_sweep`'s names, and no other sweep.
            (count(concat!("sweep", "(")) == 2, "no other sweep"),
            (count(builder) == 1, "one thread builder"),
            (count(name) == 1, "the thread's name"),
            (
                count(concat!("thread::", "spawn(")) == 0,
                "no unnamed thread",
            ),
            (
                at(started) < at(builder) && at(builder) < at(name) && at(name) < at(".spawn("),
                "built, named, then spawned",
            ),
        ];
        checks
            .into_iter()
            .find(|(held, _)| !held)
            .map(|(_, what)| what)
    }

    /// No test may call the entry on macOS (it would look at the real cache
    /// directory), so its macOS branch is read from the source, in both line
    /// endings. A branch that sweeps the update directory without the gate
    /// is refused.
    #[test]
    fn the_entry_sweeps_only_what_the_gate_gives_on_a_named_thread() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform/mod.rs");
        let lf = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for text in [&lf, &crlf] {
            let branch = sweep_entry_macos_branch(text);
            assert_eq!(sweep_entry_problem(&branch), None, "{branch}");
        }
        let planted = lf.replace(
            concat!("sweep_and_", "log(&dir)"),
            concat!(
                "sweep_and_",
                "log(&update_",
                "dir::update_",
                "dir().unwrap_or_default())"
            ),
        );
        assert_ne!(planted, lf);
        let branch = sweep_entry_macos_branch(&planted);
        assert!(sweep_entry_problem(&branch).is_some(), "{branch}");
    }

    thread_local! {
        /// The job a held spawn kept, run when the test says.
        static HELD_SWEEP: std::cell::RefCell<Option<Box<dyn FnOnce() + Send>>> =
            std::cell::RefCell::new(None);
    }

    /// A spawn that keeps the job on the test's thread.
    fn hold_sweep(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
        HELD_SWEEP.with(|held| *held.borrow_mut() = Some(job));
        Ok(())
    }

    fn run_held_sweep() {
        let job = HELD_SWEEP.with(|held| held.borrow_mut().take()).unwrap();
        job();
    }

    fn failing_spawn(_job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
        Err(io::Error::other("no thread"))
    }

    #[test]
    fn the_handle_reads_running_then_clean() {
        let handle = start_sweep(|| update_dir::Swept::Absent, hold_sweep);
        assert_eq!(handle.read(), SweepState::Running);
        run_held_sweep();
        assert_eq!(handle.read(), SweepState::Clean);
        let swept = start_sweep(
            || update_dir::Swept::Done {
                removed: 2,
                stuck: 0,
                foreign: 3,
            },
            hold_sweep,
        );
        run_held_sweep();
        assert_eq!(swept.read(), SweepState::Clean);
    }

    #[test]
    fn a_stuck_entry_a_refusal_a_panic_and_a_failed_spawn_are_not_clean() {
        let stuck = update_dir::Swept::Done {
            removed: 0,
            stuck: 1,
            foreign: 0,
        };
        assert_eq!(sweep_ended(&stuck), SweepState::NotClean);
        assert_eq!(
            sweep_ended(&update_dir::Swept::Refused),
            SweepState::NotClean
        );
        assert_eq!(sweep_ended(&update_dir::Swept::Absent), SweepState::Clean);
        let panicked = start_sweep(|| panic!("a sweep that panics"), hold_sweep);
        run_held_sweep();
        assert_eq!(panicked.read(), SweepState::NotClean);
        let unstarted = start_sweep(|| update_dir::Swept::Absent, failing_spawn);
        assert_eq!(unstarted.read(), SweepState::NotClean);
        assert_eq!(SweepHandle::none().read(), SweepState::NotClean);
    }

    #[test]
    fn the_sweeps_end_wakes_the_window() {
        let woken = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let handle = start_sweep(|| update_dir::Swept::Absent, hold_sweep);
        let counter = Arc::clone(&woken);
        handle.set_wake(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 0);
        run_held_sweep();
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
        // A wake given to a sweep that has ended is never called.
        let ended = SweepHandle::ended(SweepState::Clean);
        let counter = Arc::clone(&woken);
        ended.set_wake(Arc::new(move || {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// No update directory is the ordinary case: nothing is logged.
    #[test]
    fn an_absent_directory_logs_nothing() {
        let scratch = crate::instance::tests::Scratch::new("sweep-absent");
        let (dir, _sibling) = sweep_stand_in(&scratch);
        std::fs::remove_dir(&dir).unwrap();
        let text = crate::test_log::captured(|| {
            sweep_and_log(&dir);
        });
        assert_eq!(text, "");
        assert!(std::fs::symlink_metadata(&dir).is_err());
    }

    /// Where nothing installs, the entry refuses before it looks at
    /// anything; the update directory given is a scratch path that is
    /// never made.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_entry_moves_nothing_where_no_garim_installs() {
        use crate::updater::{SelfVerdict, Team, Version};
        let scratch = crate::instance::tests::Scratch::new("swap-entry-elsewhere");
        let verdict = SelfVerdict::Passed {
            team: Team::parse("ABCDE12345").unwrap(),
        };
        let version = Version::parse("1.2.3").unwrap();
        let expected = UpdateExpected::held(&verdict, &version).unwrap();
        let update_dir = scratch.dir().join("update");
        assert_eq!(
            swap_update_bundle(&update_dir, &expected),
            Swapped::NothingMoved(update_swap::Unmoved::Place)
        );
        assert!(std::fs::symlink_metadata(&update_dir).is_err());
    }

    /// The code lines of the swap entry's macOS arm, from its signature to
    /// the other arm's attribute, comment lines skipped, in `text`, read by
    /// lines after CRLF is turned into LF.
    fn swap_entry_macos_arm(text: &str) -> Vec<String> {
        let text = text.replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|line| line.starts_with("pub(crate) fn swap_update_bundle("))
            .expect("the entry");
        let end = start
            + lines[start..]
                .iter()
                .position(|line| line.trim() == "#[cfg(not(target_os = \"macos\"))]")
                .expect("the other arm");
        lines[start..end]
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.starts_with("//"))
            .map(str::to_owned)
            .collect()
    }

    /// No test may call the entry on macOS (it would rename
    /// `/Applications/Garim.app`), so what it hands the swap is read from
    /// its source: the installed bundle's constant, the real rename and the
    /// product's bundle check. The file is read in both line endings.
    #[test]
    fn the_entry_swaps_the_installed_bundle_with_the_real_rename_and_check() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform/mod.rs");
        let lf = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        for text in [lf, crlf] {
            let arm = swap_entry_macos_arm(&text);
            for name in ["INSTALLED_BUNDLE", "SystemRename", "check_update_bundle_at"] {
                assert!(arm.iter().any(|line| line.contains(name)), "{name}");
            }
        }
    }

    /// Where nothing installs, the unpack entry refuses before it makes or
    /// runs anything: no `new` appears in the scratch update directory.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_unpack_entry_refuses_where_no_garim_installs() {
        let scratch = crate::instance::tests::Scratch::new("unpack-entry-elsewhere");
        let update_dir = scratch.dir().join("update");
        std::fs::create_dir_all(&update_dir).unwrap();
        let zip = update_dir.join("Garim-0.1.1-macos-arm64.zip");
        std::fs::write(&zip, b"zip").unwrap();
        assert_eq!(unpack_update_at(&zip, &update_dir), Err(UnpackError::Place));
        assert!(std::fs::symlink_metadata(update_dir.join("new")).is_err());
        assert!(zip.exists());
    }

    /// The code lines of the unpack entry's macOS arm, read as the swap
    /// entry's are.
    fn unpack_entry_macos_arm(text: &str) -> Vec<String> {
        let text = text.replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .position(|line| line.starts_with("pub(crate) fn unpack_update_at("))
            .expect("the entry");
        let end = start
            + lines[start..]
                .iter()
                .position(|line| line.trim() == "#[cfg(not(target_os = \"macos\"))]")
                .expect("the other arm");
        lines[start..end]
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.starts_with("//"))
            .map(str::to_owned)
            .collect()
    }

    /// No test may call the unpack entry on macOS (it runs the system's
    /// tools), so what it hands on is read from its source: the module's
    /// unpack, called with the zip, then the update directory, then the
    /// system's tools, read without white space. The file is read in both
    /// line endings.
    #[test]
    fn the_unpack_entry_hands_on_the_system_tools() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/platform/mod.rs");
        let lf = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");
        let call = "update_unpack::unpack_update(zip,update_dir,&mutupdate_unpack::SystemTools)";
        for text in [lf, crlf] {
            let arm: String = unpack_entry_macos_arm(&text)
                .concat()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            assert!(arm.contains(call), "{arm}");
        }
    }

    /// An update directory with `new` holding a tree, and `old` beside it.
    fn update_dir_with_new(scratch: &crate::instance::tests::Scratch) -> PathBuf {
        let update_dir = scratch.dir().join("update");
        let inner = update_dir.join("new").join("Garim.app").join("Contents");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(inner.join("Info.plist"), b"plist").unwrap();
        std::fs::create_dir_all(update_dir.join("old")).unwrap();
        update_dir
    }

    #[test]
    fn the_discard_removes_new_and_nothing_beside_it() {
        let scratch = crate::instance::tests::Scratch::new("discard-new");
        let update_dir = update_dir_with_new(&scratch);
        assert!(discard_unpacked(&update_dir));
        assert!(std::fs::symlink_metadata(update_dir.join("new")).is_err());
        assert!(update_dir.join("old").is_dir());
    }

    #[test]
    fn the_discard_of_nothing_is_a_clean_answer() {
        let scratch = crate::instance::tests::Scratch::new("discard-nothing");
        let update_dir = scratch.dir().join("update");
        std::fs::create_dir_all(&update_dir).unwrap();
        assert!(discard_unpacked(&update_dir));
        assert!(discard_unpacked(&scratch.dir().join("never-made")));
    }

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

    #[test]
    fn the_marker_reads_front_back_and_nothing_else() {
        let of = |value: Option<&str>| marker_of(value.map(std::ffi::OsStr::new));
        let none = RestartMarker {
            successor: false,
            activate: false,
            silent: false,
            update_start: None,
        };
        assert_eq!(
            of(Some("front")),
            RestartMarker {
                successor: true,
                activate: true,
                silent: false,
                update_start: None,
            }
        );
        assert_eq!(
            of(Some("back")),
            RestartMarker {
                successor: true,
                activate: false,
                silent: false,
                update_start: None,
            }
        );
        for other in [
            None,
            Some(""),
            Some("FRONT"),
            Some("front "),
            Some("Back"),
            Some("1"),
            Some("update"),
            Some("Update-Silent"),
            Some("update-silent "),
            Some("update-silentx"),
            Some("update-pressed\n"),
            Some("update_pressed"),
        ] {
            assert_eq!(of(other), none, "{other:?}");
        }
    }

    /// Each update word reads as its kind of update start and as no
    /// successor; of the two, only the unattended start gets the hook that
    /// opens it behind, and only on macOS.
    #[test]
    fn the_marker_reads_the_two_update_words_and_only_the_unattended_one_opens_behind() {
        let of = |value: &str| marker_of(Some(std::ffi::OsStr::new(value)));
        for (word, start) in [
            ("update-silent", UpdateStart::Unattended),
            ("update-pressed", UpdateStart::Pressed),
        ] {
            let marker = of(word);
            assert_eq!(
                marker,
                RestartMarker {
                    successor: false,
                    activate: false,
                    silent: false,
                    update_start: Some(start),
                },
                "{word}"
            );
            // Only the unattended start opens behind (on macOS): it may
            // start with no window.
            let behind = start == UpdateStart::Unattended && cfg!(target_os = "macos");
            assert_eq!(event_loop_hook(marker).is_some(), behind, "{word}");
        }
    }

    #[test]
    fn the_marker_reads_back_silent_as_a_silent_successor() {
        assert_eq!(
            marker_of(Some(std::ffi::OsStr::new("back-silent"))),
            RestartMarker {
                successor: true,
                activate: false,
                silent: true,
                update_start: None,
            }
        );
        for word in ["front", "back", "update-silent", "update-pressed"] {
            assert!(
                !marker_of(Some(std::ffi::OsStr::new(word))).silent,
                "{word}"
            );
        }
    }

    #[test]
    fn near_misses_of_back_silent_read_as_no_marker() {
        let none = RestartMarker {
            successor: false,
            activate: false,
            silent: false,
            update_start: None,
        };
        for other in [
            "back_silent",
            "Back-Silent",
            "back-silent ",
            " back-silent",
            "back-silent\n",
            "back-silentx",
            "backsilent",
            "silent",
            "front-silent",
        ] {
            assert_eq!(
                marker_of(Some(std::ffi::OsStr::new(other))),
                none,
                "{other:?}"
            );
        }
    }

    #[test]
    fn the_restarts_environment_replaces_an_inherited_update_word() {
        for (handed, word) in [(Handed::Back, "back"), (Handed::Front, "front")] {
            let vars = inherited(&[
                ("HOME", "/Users/someone"),
                (RESTART_MARKER, "update-pressed"),
            ]);
            assert_eq!(
                successor_environment(vars, handed),
                owned(&[("HOME", "/Users/someone"), (RESTART_MARKER, word)]),
                "{word}"
            );
        }
    }

    #[test]
    fn the_restarts_environment_hands_on_the_given_word() {
        for (handed, word) in [
            (Handed::Front, "front"),
            (Handed::Back, "back"),
            (Handed::BackSilent, "back-silent"),
        ] {
            assert_eq!(handed.word(), word);
            for given in ["front", "back", "back-silent", "update-silent"] {
                let vars = inherited(&[("HOME", "/Users/someone"), (RESTART_MARKER, given)]);
                assert_eq!(
                    successor_environment(vars, handed),
                    owned(&[("HOME", "/Users/someone"), (RESTART_MARKER, word)]),
                    "{given} {handed:?}"
                );
            }
            // What is handed on reads back as the marker it stands for.
            let marker = marker_of(Some(std::ffi::OsStr::new(word)));
            assert!(marker.successor, "{word}");
            assert_eq!(marker.activate, handed.activates(), "{word}");
            assert_eq!(marker.silent, handed == Handed::BackSilent, "{word}");
        }
    }

    #[test]
    fn only_front_activates() {
        assert!(Handed::Front.activates());
        assert!(!Handed::Back.activates());
        assert!(!Handed::BackSilent.activates());
    }

    #[test]
    fn system_settings_and_the_password_dialog_are_busy() {
        assert_eq!(
            frontmost_of(Some("com.apple.systempreferences")),
            Frontmost::Busy
        );
        assert_eq!(
            frontmost_of(Some("com.apple.SecurityAgent")),
            Frontmost::Busy
        );
        assert_eq!(frontmost_of(None), Frontmost::Unknown);
        for clear in [
            "me.netwalk.garim",
            "com.apple.finder",
            "",
            "com.apple.SystemPreferences",
        ] {
            assert_eq!(frontmost_of(Some(clear)), Frontmost::Clear, "{clear}");
        }
    }

    #[test]
    fn the_bundle_is_the_third_parent_ending_in_app() {
        let exe = std::path::Path::new("/Applications/Garim.app/Contents/MacOS/garim-app");
        assert_eq!(
            bundle_of(exe),
            Some(std::path::PathBuf::from("/Applications/Garim.app"))
        );
    }

    #[test]
    fn an_executable_outside_a_bundle_has_none() {
        for exe in [
            "/Users/someone/garim/target/debug/garim-app",
            "/Applications/Garim.app/Contents/garim-app",
            "/Garim.app/garim-app",
            "garim-app",
            "/Applications/Garim.apps/Contents/MacOS/garim-app",
            "/x.app/a/b/garim-app",
            "/x.app/Contents/Resources/garim-app",
            "/x.app/Other/MacOS/garim-app",
        ] {
            assert_eq!(bundle_of(std::path::Path::new(exe)), None, "{exe}");
        }
    }

    /// A name or a value that is not UTF-8.
    #[cfg(unix)]
    fn not_utf8() -> std::ffi::OsString {
        use std::os::unix::ffi::OsStringExt as _;
        std::ffi::OsString::from_vec(vec![b'x', 0xff])
    }

    /// A name or a value that is not UTF-8.
    #[cfg(windows)]
    fn not_utf8() -> std::ffi::OsString {
        use std::os::windows::ffi::OsStringExt as _;
        std::ffi::OsString::from_wide(&[u16::from(b'x'), 0xD800])
    }

    #[test]
    fn the_marker_replaces_an_inherited_one_and_non_utf8_entries_are_left_out() {
        let vars = || {
            inherited(&[
                ("HOME", "/Users/someone"),
                (RESTART_MARKER, "front"),
                ("LANG", "ko_KR.UTF-8"),
            ])
        };
        assert_eq!(
            successor_environment(vars(), Handed::Back),
            owned(&[
                ("HOME", "/Users/someone"),
                ("LANG", "ko_KR.UTF-8"),
                (RESTART_MARKER, "back"),
            ])
        );
        assert_eq!(
            successor_environment(vars(), Handed::Front),
            owned(&[
                ("HOME", "/Users/someone"),
                ("LANG", "ko_KR.UTF-8"),
                (RESTART_MARKER, "front"),
            ])
        );
    }

    /// This process's variables as a test hands them in: `list`, then a
    /// name and a value that are not UTF-8.
    fn inherited(
        list: &[(&str, &str)],
    ) -> impl Iterator<Item = (std::ffi::OsString, std::ffi::OsString)> + use<> {
        list.iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect::<Vec<_>>()
            .into_iter()
            .chain([(not_utf8(), "value".into()), ("NAME".into(), not_utf8())])
    }

    fn owned(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn the_update_environment_replaces_an_inherited_marker() {
        let starts = [
            (UpdateStart::Unattended, "update-silent"),
            (UpdateStart::Pressed, "update-pressed"),
        ];
        for given in ["front", "back", "update-pressed"] {
            for (start, word) in starts {
                let vars = inherited(&[
                    ("HOME", "/Users/someone"),
                    (RESTART_MARKER, given),
                    ("LANG", "ko_KR.UTF-8"),
                ]);
                assert_eq!(
                    update_environment(vars, start),
                    owned(&[
                        ("HOME", "/Users/someone"),
                        ("LANG", "ko_KR.UTF-8"),
                        (RESTART_MARKER, word),
                    ]),
                    "{given} {start:?}"
                );
            }
        }
    }

    /// The lines of `source` after CRLF is made LF, comment lines left out.
    fn code_lines(source: &str) -> Vec<String> {
        source
            .replace("\r\n", "\n")
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .map(str::to_owned)
            .collect()
    }

    /// `lines` joined with every whitespace character taken out, so that
    /// rustfmt's layout does not decide a match.
    fn stripped(lines: &[String]) -> String {
        lines.concat().split_whitespace().collect()
    }

    /// The launch of an update can only start `/Applications/Garim.app`,
    /// with the caller's start and activation: the entry's macOS arm is
    /// the one call with the update's environment, and the macOS function
    /// names the installed bundle and never the running one. Read as text,
    /// since no test may start an application.
    #[test]
    fn the_launch_of_an_update_names_the_installed_bundle() {
        let crlf = |text: &str| text.replace('\n', "\r\n");
        let on_macos = concat!("#[cfg(target_os", " = \"macos\")]");
        let elsewhere = concat!("#[cfg(not(target_os", " = \"macos\"))]");
        let entry_line = concat!("pub(crate) fn launch_", "installed_bundle(");
        let call = concat!(
            "macos::launch_",
            "installed_bundle(update_environment(std::env::vars_os(),start),activate,done"
        );
        let own = include_str!("mod.rs");
        for source in [own.to_owned(), crlf(own)] {
            let lines = code_lines(&source);
            let entry = lines
                .iter()
                .position(|line| line.starts_with(entry_line))
                .unwrap();
            let from = entry
                + lines[entry..]
                    .iter()
                    .position(|l| l.trim() == on_macos)
                    .unwrap();
            let to = from
                + lines[from..]
                    .iter()
                    .position(|l| l.trim() == elsewhere)
                    .unwrap();
            let arm = stripped(&lines[from + 1..to]);
            assert_eq!(arm.matches(call).count(), 1, "{arm}");
            assert!(!arm.contains("let"), "{arm}");
        }
        let fn_line = concat!("fn launch_", "installed_bundle(");
        let mac = include_str!("macos.rs");
        for source in [mac.to_owned(), crlf(mac)] {
            let lines = code_lines(&source);
            let from = lines.iter().position(|l| l.contains(fn_line)).unwrap();
            let to = from + lines[from..].iter().position(|l| l == "}").unwrap();
            let body = stripped(&lines[from..to]);
            for once in [
                concat!("INSTALLED_", "BUNDLE"),
                concat!(
                    "from_directory_path(Path::new(super::INSTALLED_",
                    "BUNDLE))"
                ),
                concat!("setActivates", "(activate)"),
                concat!("setActivates", "("),
                concat!("setCreatesNewApplicationInstance", "(true)"),
                concat!("setCreatesNewApplicationInstance", "("),
                concat!("setEnvironment", "("),
                concat!("setEnvironment", "(&dictionary)"),
                concat!(
                    "iferror.is_null(){Launch::",
                    "Launched}else{Launch::Refused}"
                ),
            ] {
                assert_eq!(body.matches(once).count(), 1, "{once}: {body}");
            }
            let pairs = concat!("environment", ".iter()");
            assert_eq!(body.matches(pairs).count(), 2, "{body}");
            for never in [
                concat!("current_", "exe"),
                concat!("main", "Bundle"),
                concat!("env::", "args"),
                concat!("let", "activate"),
                concat!("let", "environment"),
                concat!("vars_", "os"),
                concat!("successor_", "environment"),
            ] {
                assert!(!body.contains(never), "{never}: {body}");
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_entry_refuses_where_no_garim_installs() {
        for start in [UpdateStart::Unattended, UpdateStart::Pressed] {
            let answers = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let kept = std::sync::Arc::clone(&answers);
            launch_installed_bundle(
                start,
                true,
                Box::new(move |launch| kept.lock().unwrap().push(launch)),
            );
            assert_eq!(*answers.lock().unwrap(), [Launch::Refused], "{start:?}");
        }
    }

    /// Every word of the marker, and none: the starts that must not take
    /// the front get the hook (on macOS), the others do not.
    #[test]
    fn the_hook_is_given_to_an_unattended_update_start_and_the_back_words_and_not_to_a_pressed_one()
    {
        let hooked = |value: Option<&str>| {
            event_loop_hook(marker_of(value.map(std::ffi::OsStr::new))).is_some()
        };
        for word in ["back", "back-silent", "update-silent"] {
            assert_eq!(hooked(Some(word)), cfg!(target_os = "macos"), "{word}");
        }
        for word in ["front", "update-pressed", "", "BACK", "update-silent "] {
            assert!(!hooked(Some(word)), "{word:?}");
        }
        assert!(!hooked(None));
    }

    /// Off the main thread nothing is set on any system; on systems other
    /// than macOS nothing is set at all.
    #[test]
    fn window_opaque_sets_nothing_off_macos_or_off_the_main_thread() {
        let counts = std::thread::spawn(|| (window_opaque(false), window_opaque(true)))
            .join()
            .unwrap();
        assert_eq!(counts, (0, 0));
    }

    /// The wiring no other test can see: the window's call reaches the
    /// macOS walk on macOS, and elsewhere sets nothing. Read from the
    /// source, so it runs on every system; by lines, with either line
    /// ending.
    #[test]
    fn window_opaque_calls_the_macos_function_on_macos_and_nothing_elsewhere() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("mod.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let lines: Vec<&str> = text.lines().collect();
            let signature = "pub(crate) fn window_opaque(opaque: bool) -> usize {";
            let Some(start) = lines.iter().position(|l| *l == signature) else {
                panic!("mod.rs has no line `{signature}`");
            };
            let Some(length) = lines[start..].iter().position(|l| *l == "}") else {
                panic!("`window_opaque` has no line that is exactly `}}`");
            };
            let body: String = lines[start..start + length]
                .concat()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let arms = concat!(
                "#[cfg(target_os=\"macos\")]returnmacos::window_opaque(opaque);",
                "#[cfg(not(target_os=\"macos\"))]{let_=opaque;0"
            );
            assert!(body.contains(arms), "{ending:?}: {body}");
            assert_eq!(body.matches("macos::window_opaque(").count(), 1, "{body}");
        }
    }

    /// The wiring no other test can see on a system other than Windows: the
    /// creator's call reaches winit's setter, with `false`, on Windows only,
    /// and elsewhere does nothing. Read from the source, so it runs on every
    /// system; by lines, with either line ending.
    #[test]
    fn clear_undecorated_shadow_calls_winit_on_windows_and_nothing_elsewhere() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("mod.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let lines: Vec<&str> = text.lines().collect();
            let signature =
                "pub(crate) fn clear_undecorated_shadow(cc: &eframe::CreationContext<'_>) {";
            let Some(start) = lines.iter().position(|l| *l == signature) else {
                panic!("mod.rs has no line `{signature}`");
            };
            let Some(length) = lines[start..].iter().position(|l| *l == "}") else {
                panic!("`clear_undecorated_shadow` has no line that is exactly `}}`");
            };
            let body: String = lines[start..start + length]
                .concat()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let arms = concat!(
                "#[cfg(windows)]{usewinit::platform::windows::WindowExtWindowsas_;",
                "ifletSome(window)=cc.winit_window(){window.set_undecorated_shadow(false);}}",
                "#[cfg(not(windows))]{let_=cc;}"
            );
            assert!(body.contains(arms), "{ending:?}: {body}");
            assert_eq!(body.matches("set_undecorated_shadow(").count(), 1, "{body}");
        }
    }

    /// Both icons of the executable's group, when both load; the pixels
    /// are then not asked for.
    #[test]
    fn the_resource_icons_are_taken_when_both_load() {
        let asked = std::cell::Cell::new(0);
        let found = WindowIcons {
            small: Some("small"),
            big: Some("big"),
        };
        let chosen = choose_icons(found, || {
            asked.set(asked.get() + 1);
            Some("pixels")
        });
        let resource = WindowIcons {
            small: Some("small"),
            big: Some("big"),
        };
        assert_eq!(chosen, (IconSource::Resource, resource));
        assert_eq!(asked.get(), 0);
    }

    /// One icon of the group missing (or both): the pixels' icon stands for
    /// both, so the window never shows one picture small and another big.
    #[test]
    fn the_pixels_stand_in_when_either_resource_icon_is_missing() {
        let pixels = WindowIcons {
            small: Some("pixels"),
            big: Some("pixels"),
        };
        for (small, big) in [(None, Some("big")), (Some("small"), None), (None, None)] {
            let chosen = choose_icons(WindowIcons { small, big }, || Some("pixels"));
            assert_eq!(
                chosen,
                (IconSource::Pixels, pixels.clone()),
                "{small:?} {big:?}"
            );
        }
    }

    /// Neither the group nor the pixels: no icon at all, said so.
    #[test]
    fn no_icon_at_all_reports_none() {
        let found = WindowIcons {
            small: None,
            big: Some("big"),
        };
        let none = WindowIcons::<&str> {
            small: None,
            big: None,
        };
        assert_eq!(choose_icons(found, || None), (IconSource::Missing, none));
    }

    /// The group the window loads is the one the build script writes into
    /// the executable. Read from the source, by lines, with either line
    /// ending.
    #[test]
    fn the_icon_group_is_the_one_the_build_script_writes() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("../../build_icon_res.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let group: Vec<&str> = text
                .lines()
                .filter(|l| l.contains("push_entry(&mut res, RT_GROUP_ICON,"))
                .collect();
            let wanted = format!("push_entry(&mut res, RT_GROUP_ICON, {ICON_GROUP}, GROUP_FLAGS,");
            assert_eq!(group.len(), 1, "{ending:?}: {group:?}");
            assert!(group[0].contains(&wanted), "{ending:?}: {group:?}");
        }
    }

    /// The wiring no other test can see on a system other than Windows: on
    /// Windows the small icon is the group's at the small side and the big
    /// one the group's at the system's default size, each handed to its own
    /// setter; elsewhere nothing is done. Read from the source, so it runs
    /// on every system; by lines, with either line ending.
    #[test]
    fn set_window_icons_calls_winit_on_windows_and_nothing_elsewhere() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("mod.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let lines: Vec<&str> = text.lines().collect();
            let signature = "pub(crate) fn set_window_icons(";
            let Some(start) = lines.iter().position(|l| *l == signature) else {
                panic!("mod.rs has no line `{signature}`");
            };
            let Some(length) = lines[start..].iter().position(|l| *l == "}") else {
                panic!("`set_window_icons` has no line that is exactly `}}`");
            };
            let body: String = lines[start..start + length]
                .concat()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let (Some(windows), Some(elsewhere)) = (
                body.find("#[cfg(windows)]{"),
                body.find("#[cfg(not(windows))]{let_=(cc,pixels);}"),
            ) else {
                panic!("{ending:?}: the two arms are not in {body}");
            };
            let arm = &body[windows..elsewhere];
            for needle in [
                "letsize=PhysicalSize::new(side,side);",
                "small:Icon::from_resource(ICON_GROUP,Some(size)).ok()",
                "big:Icon::from_resource(ICON_GROUP,None).ok()",
                "window.set_window_icon(icons.small)",
                "window.set_taskbar_icon(icons.big)",
            ] {
                assert_eq!(body.matches(needle).count(), 1, "{needle} in {body}");
                assert!(arm.contains(needle), "{needle} in {arm}");
            }
            let side = "letside=(16.0*window.scale_factor()).round().clamp(16.0,256.0)";
            assert!(arm.contains(side), "{side} in {arm}");
        }
    }

    /// The library's own test binary links no icon group (only the
    /// executable does), so a green run here is no proof of the resource
    /// path: `main.rs`'s tests hold that one.
    #[cfg(windows)]
    #[test]
    fn the_test_binary_carries_no_icon_group() {
        use winit::platform::windows::IconExtWindows as _;
        assert!(winit::window::Icon::from_resource(ICON_GROUP, None).is_err());
    }

    /// The fallback's pixels make an icon winit takes.
    #[cfg(windows)]
    #[test]
    fn the_pixels_make_a_windows_icon() {
        let data = crate::window::chrome::app_icon_pixels().expect("the app icon decodes");
        assert!(winit::window::Icon::from_rgba(data.rgba, data.width, data.height).is_ok());
    }

    /// The real start on Windows (the look reaches the session service;
    /// what it reads is not asserted).
    #[cfg(windows)]
    #[test]
    fn watch_lock_starts_a_watch_on_windows() {
        assert!(watch_lock(Box::new(|_| {})).is_some());
    }

    /// A window start only signals the running Garim's event: the ask
    /// opens it for setting and never makes one, so a start with no Garim
    /// running leaves no object under the name. Read from the source, so
    /// it runs on every system; by lines, with either line ending.
    #[test]
    fn the_ask_opens_for_setting_and_never_creates() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("windows.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let lines: Vec<&str> = text.lines().collect();
            let Some(start) = lines.iter().position(|l| l.starts_with("fn ask(")) else {
                panic!("windows.rs has no line starting with `fn ask(`");
            };
            let Some(length) = lines[start..].iter().position(|l| *l == "}") else {
                panic!("`ask` has no line that is exactly `}}`");
            };
            let body = lines[start..start + length].join("\n");
            assert!(body.contains("OpenEventW(EVENT_MODIFY_STATE, 0,"), "{body}");
            for name in ["CreateEventW", "make_event"] {
                assert!(!body.contains(name), "{name} in {body}");
            }
        }
    }

    /// Linux has no reopen notice; the macOS hook is tested in `macos`.
    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn there_is_no_reopen_hook_on_linux() {
        assert!(on_reopen(Box::new(|| {})).is_none());
    }

    #[test]
    fn reader_demand_table() {
        for (system, on) in [
            (System::Macos, true),
            (System::Windows, false),
            (System::Linux, false),
        ] {
            assert_eq!(reader_demand(system), on, "{system:?}");
        }
    }

    #[test]
    fn auto_update_table() {
        for (system, on) in [
            (System::Macos, true),
            (System::Windows, true),
            (System::Linux, false),
        ] {
            assert_eq!(auto_update(system), on, "{system:?}");
        }
    }

    /// Only Windows says under 자동 업데이트 how Garim updates by itself.
    #[test]
    fn auto_update_note_table() {
        for (system, on) in [
            (System::Macos, false),
            (System::Windows, true),
            (System::Linux, false),
        ] {
            assert_eq!(auto_update_note(system), on, "{system:?}");
        }
    }

    /// macOS asks its self-check whatever the copy; Windows checks unasked
    /// only from its installed place in a release build; Linux never.
    #[test]
    fn unasked_by_table() {
        use crate::updater::Unasked;
        for in_place in [false, true] {
            for release in [false, true] {
                let at = (in_place, release);
                assert_eq!(
                    unasked_by(System::Macos, in_place, release),
                    Unasked::BySelfCheck,
                    "{at:?}"
                );
                assert_eq!(
                    unasked_by(System::Windows, in_place, release),
                    Unasked::Fixed(in_place && release),
                    "{at:?}"
                );
                assert_eq!(
                    unasked_by(System::Linux, in_place, release),
                    Unasked::Fixed(false),
                    "{at:?}"
                );
            }
        }
    }

    #[test]
    fn only_macos_and_windows_have_a_file_panel() {
        for (system, on) in [
            (System::Macos, true),
            (System::Windows, true),
            (System::Linux, false),
        ] {
            assert_eq!(file_panel(system), on, "{system:?}");
        }
    }

    /// A future that is pending until another thread gives it its value;
    /// it says on `polled` each time it stores a waker, so the giver acts
    /// only after the waiting thread has parked on it at least once.
    struct Later {
        slot: std::sync::Arc<std::sync::Mutex<(Option<PathBuf>, Option<std::task::Waker>)>>,
        polled: std::sync::mpsc::Sender<()>,
    }

    impl std::future::Future for Later {
        type Output = Option<PathBuf>;

        fn poll(
            self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<PathBuf>> {
            let mut slot = self.slot.lock().unwrap();
            if let Some(path) = slot.0.take() {
                return std::task::Poll::Ready(Some(path));
            }
            slot.1 = Some(cx.waker().clone());
            let _ = self.polled.send(());
            std::task::Poll::Pending
        }
    }

    fn real_spawn(job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
        std::thread::Builder::new().spawn(job).map(|_| ())
    }

    /// `done` sends what it was given; the channel ends when `done` is gone.
    fn recorded() -> (PickDone, std::sync::mpsc::Receiver<Option<PathBuf>>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            Box::new(move |picked| {
                let _ = tx.send(picked);
            }),
            rx,
        )
    }

    const BOUND: Duration = Duration::from_secs(10);

    #[test]
    fn the_waiting_thread_awaits_a_future_completed_later_and_answers_once() {
        let slot = std::sync::Arc::new(std::sync::Mutex::new((None, None)));
        let (polled_tx, polled) = std::sync::mpsc::channel();
        let future = Later {
            slot: std::sync::Arc::clone(&slot),
            polled: polled_tx,
        };
        let (done, answers) = recorded();
        wait_on_thread(Box::pin(future), &real_spawn, done);
        polled.recv_timeout(BOUND).unwrap();
        let waker = {
            let mut slot = slot.lock().unwrap();
            slot.0 = Some(PathBuf::from("picked.png"));
            slot.1.take().unwrap()
        };
        std::thread::Builder::new()
            .spawn(move || waker.wake())
            .unwrap();
        assert_eq!(
            answers.recv_timeout(BOUND).unwrap(),
            Some(PathBuf::from("picked.png"))
        );
        assert_eq!(
            answers.recv_timeout(BOUND),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_dropped_done_answers_nothing_chosen() {
        let (done, answers) = recorded();
        drop(Answer::new(done));
        assert_eq!(answers.try_recv(), Ok(None));
        assert_eq!(
            answers.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn a_waiter_that_cannot_start_answers_nothing_chosen_once() {
        let (done, answers) = recorded();
        let failing = |_job: Box<dyn FnOnce() + Send>| Err(io::Error::other("no thread"));
        wait_on_thread(Box::pin(std::future::pending()), &failing, done);
        assert_eq!(answers.try_recv(), Ok(None));
        assert_eq!(
            answers.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        );
    }

    #[test]
    fn a_waiter_that_panics_answers_nothing_chosen_once() {
        let (done, answers) = recorded();
        let panicking = std::future::poll_fn(|_| -> std::task::Poll<Option<PathBuf>> {
            panic!("the future failed")
        });
        wait_on_thread(Box::pin(panicking), &real_spawn, done);
        assert_eq!(answers.recv_timeout(BOUND).unwrap(), None);
        assert_eq!(
            answers.recv_timeout(BOUND),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn with_no_panel_the_pick_answers_nothing_chosen() {
        let (done, answers) = recorded();
        pick_picture(None, "Pictures", &real_spawn, done);
        assert_eq!(answers.try_recv(), Ok(None));
    }

    #[test]
    fn the_stall_bound_is_for_windows_only() {
        for (system, bound) in [
            (System::Macos, None),
            (System::Windows, Some(Duration::from_secs(60))),
            (System::Linux, None),
        ] {
            assert_eq!(stall_bound(system), bound, "{system:?}");
        }
    }

    /// Windows only, both switches.
    #[test]
    fn needs_shown_table() {
        use crate::keeper::NeedsShown;
        let both = NeedsShown {
            as_is: true,
            covering_off: true,
        };
        for (system, needs) in [
            (System::Macos, NeedsShown::default()),
            (System::Windows, both),
            (System::Linux, NeedsShown::default()),
        ] {
            assert_eq!(needs_shown(system), needs, "{system:?}");
        }
    }

    #[test]
    fn the_reader_wait_bounds_by_system() {
        for (system, gone, unknown) in [
            (
                System::Macos,
                Duration::from_millis(500),
                Duration::from_secs(6),
            ),
            (
                System::Windows,
                Duration::from_secs(2),
                Duration::from_secs(6),
            ),
            (System::Linux, Duration::ZERO, Duration::ZERO),
        ] {
            assert_eq!(reader_gone_after(system), gone, "{system:?}");
            assert_eq!(reader_unknown_after(system), unknown, "{system:?}");
        }
    }

    const ADDRESSES: [Address; 6] = [
        Address::Homepage,
        Address::Email,
        Address::Github,
        Address::Releases,
        Address::CameraSettings,
        Address::CameraExtensionSettings,
    ];

    #[test]
    fn the_extension_settings_address_is_the_layouts_constant() {
        assert_eq!(
            extension_pane(SettingsLayout::SequoiaOrLater),
            "x-apple.systempreferences:com.apple.ExtensionsPreferences?extensionPointIdentifier=com.apple.system_extension.cmio.extension-point"
        );
        assert_eq!(
            extension_pane(SettingsLayout::Sonoma),
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension"
        );
        assert_eq!(
            Address::CameraExtensionSettings.text(),
            extension_pane(settings_layout())
        );
        if SYSTEM != System::Macos {
            assert_eq!(settings_layout(), SettingsLayout::SequoiaOrLater);
        }
    }

    #[test]
    fn the_layout_is_sonoma_only_for_major_version_14() {
        assert_eq!(layout_for(14), SettingsLayout::Sonoma);
        for major in [15, 16, 26] {
            assert_eq!(layout_for(major), SettingsLayout::SequoiaOrLater, "{major}");
        }
    }

    #[test]
    fn the_opened_addresses_are_the_shown_ones() {
        use crate::window::info_view::{EMAIL, GITHUB, HOMEPAGE};
        assert_eq!(Address::Homepage.text(), format!("https://{HOMEPAGE}"));
        assert_eq!(Address::Email.text(), format!("mailto:{EMAIL}"));
        assert_eq!(Address::Github.text(), format!("https://{GITHUB}"));
        assert_eq!(Address::Github.text(), "https://github.com/ndotcom");
        // The newest release under the section shown: GitHub redirects
        // `/latest` to that release's own page, so no text shown before the
        // release exists could be the final address.
        use crate::window::info_view::RELEASES_SHOWN;
        assert_eq!(
            Address::Releases.text(),
            format!("https://{RELEASES_SHOWN}/latest")
        );
    }

    /// Both panes' texts on every host; `text()` gives this build's.
    #[test]
    fn the_camera_settings_address_is_this_systems_pane() {
        assert_eq!(
            MACOS_CAMERA_PANE,
            "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_Camera"
        );
        assert_eq!(WINDOWS_CAMERA_PANE, "ms-settings:privacy-webcam");
        let expected = if SYSTEM == System::Macos {
            MACOS_CAMERA_PANE
        } else {
            WINDOWS_CAMERA_PANE
        };
        assert_eq!(Address::CameraSettings.text(), expected);
    }

    /// The web and mail addresses are `https://` and `mailto:`; only the
    /// camera pane may use a settings scheme.
    #[test]
    fn the_addresses_have_their_schemes() {
        for address in ADDRESSES {
            let text = address.text();
            let allowed: &[&str] = match address {
                Address::Homepage | Address::Email => &["https://", "mailto:"],
                Address::Github | Address::Releases => &["https://"],
                Address::CameraSettings => &["x-apple.systempreferences:", "ms-settings:"],
                Address::CameraExtensionSettings => &["x-apple.systempreferences:"],
            };
            let scheme = allowed
                .iter()
                .filter(|scheme| text.starts_with(**scheme))
                .count();
            assert_eq!(scheme, 1, "{text}");
            assert!(!text.contains("http://"), "{text}");
        }
    }

    #[test]
    fn the_failure_line_names_the_kind_and_not_the_address() {
        use crate::window::info_view::{EMAIL, GITHUB, HOMEPAGE};
        for address in ADDRESSES {
            let line = crate::test_log::captured(|| log_failure(address, Some(31)));
            assert!(line.contains("WARN"), "{line}");
            assert!(line.contains("could not open an address"), "{line}");
            assert!(line.contains(&format!("kind={address:?}")), "{line}");
            assert!(line.contains("code=31"), "{line}");
            for shown in [HOMEPAGE, EMAIL, GITHUB, address.text()] {
                assert!(!line.contains(shown), "{line}");
            }
        }
    }
}

#[cfg(test)]
mod windows_update_tests {
    use std::fs;
    use std::io::{Read as _, Seek as _, SeekFrom};
    use std::path::Path;

    use super::*;
    use crate::instance::tests::Scratch;

    /// The component logic, with this system's own paths.
    #[cfg(unix)]
    #[test]
    fn a_path_lies_under_a_root_by_whole_components() {
        for (exe, root, under) in [
            ("/opt/Garim/garim-app", "/opt/Garim", true),
            ("/opt/Garim/bin/garim-app", "/opt", true),
            ("/opt/garim/garim-app", "/opt/GARIM", true),
            ("/opt/Garim/garim-app", "/opt/Garim/", true),
            ("/opt/Garim Two/garim-app", "/opt/Garim", false),
            ("/opt/GarimX/garim-app", "/opt/Garim", false),
            ("/opt/Garim", "/opt/Garim", false),
            ("/opt", "/opt/Garim", false),
            ("/elsewhere/garim-app", "/opt", false),
            ("opt/Garim/garim-app", "/opt/Garim", false),
            ("/opt/Garim/garim-app", "", false),
        ] {
            assert_eq!(
                lies_under(Path::new(exe), Path::new(root)),
                under,
                "{exe} under {root}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_windows_path_lies_under_program_files_by_whole_components() {
        for (exe, root, under) in [
            (
                r"\\?\C:\Program Files\Garim\garim-app.exe",
                r"\\?\C:\Program Files",
                true,
            ),
            (
                r"C:\Program Files\Garim\garim-app.exe",
                r"C:\Program Files",
                true,
            ),
            (
                r"\\?\c:\program files\Garim\garim-app.exe",
                r"\\?\C:\Program Files",
                true,
            ),
            (
                r"\\?\UNC\server\share\Apps\Garim\garim-app.exe",
                r"\\?\UNC\server\share\Apps",
                true,
            ),
            (
                r"\\?\UNC\server\share\Program Files\Garim\garim-app.exe",
                r"\\?\C:\Program Files",
                false,
            ),
            (
                r"\\?\C:\Program Files (x86)\Garim\garim-app.exe",
                r"\\?\C:\Program Files",
                false,
            ),
            (
                r"\\?\C:\Program FilesX\garim-app.exe",
                r"\\?\C:\Program Files",
                false,
            ),
            (r"\\?\C:\Program Files", r"\\?\C:\Program Files", false),
            (
                r"\\?\D:\Program Files\Garim\garim-app.exe",
                r"\\?\C:\Program Files",
                false,
            ),
            // Two spellings of one place: the caller canonicalises both,
            // so a mix is not taken as the same place.
            (
                r"C:\Program Files\Garim\garim-app.exe",
                r"\\?\C:\Program Files",
                false,
            ),
        ] {
            assert_eq!(
                lies_under(Path::new(exe), Path::new(root)),
                under,
                "{exe} under {root}"
            );
        }
    }

    #[test]
    fn manifest_target_table() {
        use crate::updater::Target;
        for (system, arch, target) in [
            (System::Macos, Arch::Aarch64, Some(Target::MacosArm64)),
            (System::Macos, Arch::X86_64, Some(Target::MacosArm64)),
            (System::Windows, Arch::X86_64, Some(Target::WindowsX64)),
            (System::Windows, Arch::Aarch64, Some(Target::WindowsArm64)),
            (System::Linux, Arch::X86_64, None),
            (System::Linux, Arch::Aarch64, None),
        ] {
            assert_eq!(manifest_target(system, arch), target, "{system:?} {arch:?}");
        }
        let arch = if cfg!(target_arch = "aarch64") {
            Arch::Aarch64
        } else {
            Arch::X86_64
        };
        assert_eq!(ARCH, arch);
    }

    #[test]
    fn macos_and_linux_are_never_in_windows_installed_place() {
        assert_eq!(installed_place(System::Macos), Some(false));
        assert_eq!(installed_place(System::Linux), Some(false));
    }

    #[cfg(not(windows))]
    #[test]
    fn off_windows_the_windows_place_is_not_known() {
        assert_eq!(installed_place(System::Windows), None);
    }

    #[cfg(windows)]
    #[test]
    fn program_files_dir_is_an_absolute_directory() {
        let dir = windows::program_files_dir().expect("Program Files is read");
        assert!(dir.is_absolute(), "{dir:?}");
        assert!(dir.is_dir(), "{dir:?}");
    }

    #[test]
    fn an_update_event_name_has_the_prefix_and_32_hex_digits() {
        let name = update_event_name();
        let digits = name
            .strip_prefix(r"Local\me.netwalk.garim.update-")
            .expect("the prefix");
        assert_eq!(digits.len(), 32, "{name}");
        assert!(
            digits
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "{name}"
        );
    }

    #[test]
    fn two_update_event_names_differ() {
        assert_ne!(update_event_name(), update_event_name());
    }

    #[test]
    fn the_quiet_switches_are_the_three_setup_takes() {
        assert_eq!(SETUP_QUIET, ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
    }

    #[cfg(not(windows))]
    #[test]
    fn off_windows_no_update_event_is_made_and_no_setup_is_started() {
        let made = make_update_event(Box::new(|| {}));
        assert_eq!(
            made.err().map(|error| error.kind()),
            Some(io::ErrorKind::Unsupported)
        );
        let (_scratch, path) = file_holding("unsupported", b"setup");
        let file = open_held(&path).unwrap();
        let started = start_setup(&file, &path, "Local\\x", 1);
        assert_eq!(
            started.err().map(|error| error.kind()),
            Some(io::ErrorKind::Unsupported)
        );
    }

    /// A scratch file holding `bytes`.
    fn file_holding(name: &str, bytes: &[u8]) -> (Scratch, std::path::PathBuf) {
        let scratch = Scratch::new(&format!("held-{name}"));
        let dir = scratch.dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Garim-setup.exe");
        fs::write(&path, bytes).unwrap();
        (scratch, path)
    }

    /// A missing file is `Gone`; on Windows a sharing or lock violation
    /// (raw errors 32 and 33) is `Busy`; everything else, and those two
    /// numbers off Windows, is `Other`.
    #[test]
    fn an_open_error_is_classed_gone_busy_or_other() {
        let class = |error: io::Error| open_held_class(&error);
        assert_eq!(class(io::ErrorKind::NotFound.into()), OpenHeld::Gone);
        assert_eq!(
            class(io::ErrorKind::PermissionDenied.into()),
            OpenHeld::Other
        );
        assert_eq!(class(io::Error::other("x")), OpenHeld::Other);
        let busy = if cfg!(windows) {
            OpenHeld::Busy
        } else {
            OpenHeld::Other
        };
        for code in [32, 33] {
            assert_eq!(class(io::Error::from_raw_os_error(code)), busy, "{code}");
        }
        assert_eq!(class(io::Error::from_raw_os_error(5)), OpenHeld::Other);
        let (_scratch, path) = file_holding("gone", b"x");
        fs::remove_file(&path).unwrap();
        assert_eq!(open_held(&path).err(), Some(OpenHeld::Gone));
    }

    #[test]
    fn a_held_file_reads_what_is_on_disk() {
        let (_scratch, path) = file_holding("reads", b"signed bytes");
        let mut file = open_held(&path).unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
        let mut read = Vec::new();
        file.read_to_end(&mut read).unwrap();
        assert_eq!(read, b"signed bytes");
    }

    /// While Garim holds the file, nobody can write, replace or remove it.
    #[cfg(windows)]
    #[test]
    fn a_held_file_cannot_be_written_or_removed() {
        let (_scratch, path) = file_holding("shared", b"signed bytes");
        let held = open_held(&path).unwrap();
        assert!(fs::OpenOptions::new().write(true).open(&path).is_err());
        assert!(fs::remove_file(&path).is_err());
        drop(held);
        assert!(fs::remove_file(&path).is_ok());
    }
}
