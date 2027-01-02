// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows tray, the address opener, the message box that says the
//! window could not be opened, and the lock watch's look at the session.
//!
//! The tray is a notification-area icon made with tray-icon:
//!
//! - The glyph is the committed 32 px render, black with alpha, drawn
//!   white on a dark taskbar; the taskbar's theme is the one registry
//!   value `SystemUsesLightTheme`, read with one `RegGetValueW`
//!   (`.claude/rules/rust.md`, the fourth `unsafe` exception), when a view
//!   is shown and at each refresh.
//! - A left click opens the window; a right click opens the menu, whose
//!   ids and order are shared with macOS (`tray_menu`).
//! - Windows tells whether it holds the icon only by answering a change of
//!   it: the presence is `Present` while the newest show took and the
//!   newest answer since (each refresh sets the tooltip again and reads the
//!   answer) was not a refusal, and `Unknown` otherwise, so closing the
//!   window hides it only behind an icon the shell confirmed at most one
//!   probe period ago. The two facts are logged as two booleans when they
//!   change.
//!
//! Limits of that: Garim does not show its window by itself when the icon
//! is lost while the window is hidden. The icon comes back when Explorer
//! returns and tray-icon adds it again; if that fails, only starting Garim
//! again shows the window. An icon in the overflow counts as present (see
//! `presence`), also where the user has switched the overflow's button off
//! and it cannot be reached; starting Garim again shows the window there
//! too. A camera loop that an application reading Garim Camera keeps
//! goes on while the window is hidden and while the icon is lost. A
//! reader may start a new loop while the icon is known present
//! (`crate::platform::reader_demand`); while it is not, new starts wait
//! for it. While this answers anything but `Present` the keeper hands a
//! loop the replaced settings ("show as is" becomes the strong blur,
//! covering off becomes on), also for a window that is shown, and the
//! window says so.
//!
//! What that leaves:
//!
//! - An accepted probe gives `Present` again only when the last show took;
//!   `TrayState::show` retries a refused view every half `TRAY_POLL`.
//! - tray-icon adds the icon when it is made and again only when the
//!   taskbar is re-created, and tells Garim of neither result. So when the
//!   first add is refused while Explorer runs, or that later add fails, the
//!   presence stays `Unknown` until Garim is started again: the two
//!   settings send the default and a close quits.
//! - One refused probe makes it `Unknown` for at least one probe period,
//!   in which a close quits instead of hiding.
//! - An icon lost since the last probe still reads `Present` until the
//!   next probe (the refresh runs at most once per half `TRAY_POLL`, and a
//!   close reads the value of an earlier pass): for that long a shown
//!   window keeps the user's settings, and a close hides the window with
//!   no icon; starting Garim again shows it.
//!
//! The address opener: one `ShellExecuteW` with the "open" verb,
//! between `CoInitializeEx` and `CoUninitialize`, on a short-lived thread
//! of its own for each address (the fifth `unsafe` exception); and the
//! message box, shown only on a visible window station (the sixth). The
//! folder of Garim's own log is opened by the same call, only when it is
//! an existing directory.
//!
//! A thread per call, because the shell's call can block for an unbounded
//! time inside the system (Electron's `shell/common/platform_util_win.cc`
//! gives that reason for running it off the UI thread); a call that never
//! returns parks one thread, and later clicks still act. The thread is
//! detached: at quit a call still in the shell ends with the process.
//!
//! The lock watch's look ([`session_reading`], the eighth `unsafe`
//! exception): one `WTSQuerySessionInformationW` for the current session
//! with the class `WTSSessionInfoEx`; of the reply it reads the level and
//! the session's lock flags, each by an unaligned read after the length is
//! checked, and frees it with `WTSFreeMemory` before anything else runs.
//! The reply also holds the session's id and its user, domain and station
//! names; they are never read.
//!
//! Joining the console of the terminal Garim was started from
//! ([`attach_parent_console`], the tenth `unsafe` exception): one
//! `GetStdHandle` for standard error and, for a value that is neither
//! null nor invalid, one `GetFileType`; then, unless that is a disk file
//! or a pipe, one `AttachConsole` with `ATTACH_PARENT_PROCESS`, its
//! result ignored.
//!
//! The show-window event ([`ShowWatch`], [`ask_running_instance_to_show`],
//! the eleventh `unsafe` exception; ADR-0010): the running Garim makes one
//! named auto-reset event in the session's namespace and waits on it on a
//! thread of its own; a window start opens it for setting only and sets
//! it. One bit: nothing is read from the event. A name that another object
//! already holds is not trusted (it may be anyone's); the thread tries
//! again until the name is free, every 50 ms at first, then about once a
//! second. Any other failure to make the event ends the watch, and there
//! is then no activation until Garim is started again. Nothing waits for
//! the thread: dropping the watch sets its stop event and returns.
//!
//! The update event ([`update_event`]): made from the same pieces under a
//! fresh name for each pressed install; a taken name is refused at once
//! rather than waited for, the thread calls back once and ends, and
//! dropping it waits for the thread so the name is free afterwards.
//! Setup's command line ([`setup_command`]) needs no `unsafe`. The
//! Program Files folder ([`program_files_dir`]) is one `RegGetValueW` for
//! a string, into a bounded buffer.

use std::iter;
use std::os::windows::ffi::OsStrExt as _;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_INVALID_HANDLE, ERROR_SUCCESS, GetLastError,
    INVALID_HANDLE_VALUE, SetLastError, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_TYPE_DISK, FILE_TYPE_PIPE, FILE_TYPE_UNKNOWN, GetFileType,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Console::{
    ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
    RegGetValueW,
};
use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
};
use windows_sys::Win32::System::Threading::{
    CREATE_DEFAULT_ERROR_MODE, CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MB_TASKMODAL, MessageBoxW, SW_SHOWNORMAL, WSF_VISIBLE,
};
use windows_sys::core::PWSTR;

use super::lock_watch::{Reading, reading_of};
use super::tray_menu::{
    SIDE, Theme, actions, click_event, decoded, event_for, next_theme, theme_of, tinted_white,
    tray_texts,
};
use super::{Address, NoTray, TrayLabels, log_failure};
use crate::view_model::tray::{Glyph, TrayPresence};
use crate::window::tray::{Shown, TrayEvent, TrayHandle};

/// A glyph's icon for each taskbar.
struct Pair {
    /// For a light taskbar: the render as it is.
    black: Icon,
    /// For a dark taskbar.
    white: Icon,
}

impl Pair {
    fn decode(glyph: Glyph) -> Option<Pair> {
        let black = decoded(glyph)?;
        let white = tinted_white(&black);
        Some(Pair {
            white: Icon::from_rgba(white, SIDE, SIDE).ok()?,
            black: Icon::from_rgba(black, SIDE, SIDE).ok()?,
        })
    }
}

/// The eight icons, decoded once.
struct Icons {
    camera: Pair,
    mask_with_dot: Pair,
    solid_mask: Pair,
    hollow_mask: Pair,
}

impl Icons {
    fn decode() -> Option<Icons> {
        Some(Icons {
            camera: Pair::decode(Glyph::Camera)?,
            mask_with_dot: Pair::decode(Glyph::MaskWithDot)?,
            solid_mask: Pair::decode(Glyph::SolidMask)?,
            hollow_mask: Pair::decode(Glyph::HollowMask)?,
        })
    }

    fn of(&self, glyph: Glyph, theme: Theme) -> Icon {
        let pair = match glyph {
            Glyph::Camera => &self.camera,
            Glyph::MaskWithDot => &self.mask_with_dot,
            Glyph::SolidMask => &self.solid_mask,
            Glyph::HollowMask => &self.hollow_mask,
        };
        match theme {
            Theme::DarkTaskbar => pair.white.clone(),
            Theme::LightTaskbar => pair.black.clone(),
        }
    }
}

/// What the last show and the last probe of the icon came to, logged when
/// it changes: two optional booleans ("not yet seen" is logged as none)
/// under a fixed message, and nothing else, never the sentence.
///
/// A refused change of the icon is read as a lost icon, as System Informer
/// reads a failed modify ("Explorer probably died and we lost our icon",
/// `SystemInformer/notifico.c` L1318-1323 at 35c940a8). System Informer
/// then adds the icon again at once; Garim leaves that to tray-icon's
/// handler for the taskbar's re-creation. That a modify's answer says
/// whether the shell holds the icon is what LibreHardwareMonitor relies
/// on: it reads a successful modify as "the icon exists" before it tries
/// to add (`LibreHardwareMonitor.Windows.Forms/UI/NotifyIconAdv.cs`
/// L567-584 at 9e2d677c). It reads no answer of a modify of an icon it
/// believes created (L587-590), so reading a refusal as "lost" rests on
/// System Informer alone.
/// The icon's rectangle is not used: Qt's source notes that
/// `Shell_NotifyIconGetRect` answers S_FALSE for an icon in the overflow
/// on Windows 10 (`qwindowssystemtrayicon.cpp` L316-337 at 91a3d8b3), so
/// such an icon would read lost; Microsoft calls it "active, but not
/// visible in the notification area" ("Notification area"), and it counts.
#[derive(Default)]
struct Signals {
    /// Whether the newest show took (the icon and the tooltip).
    took: Option<bool>,
    /// The newest verdict on "the shell holds the icon": after a show,
    /// whether it took; after a probe, the probe's answer.
    held: Option<bool>,
}

impl Signals {
    fn observe_show(&mut self, took: bool) {
        self.observe(Signals {
            took: Some(took),
            held: Some(took),
        });
    }

    fn observe_probe(&mut self, ok: bool) {
        self.observe(Signals {
            took: self.took,
            held: Some(ok),
        });
    }

    /// `Present` only while both are true; never `Absent`, since a refusal
    /// does not say that the system has no tray host.
    fn presence(&self) -> TrayPresence {
        if self.took == Some(true) && self.held == Some(true) {
            TrayPresence::Present
        } else {
            TrayPresence::Unknown
        }
    }

    fn observe(&mut self, next: Signals) {
        if (next.took, next.held) != (self.took, self.held) {
            tracing::info!(took = ?next.took, held = ?next.held, "tray icon observed");
            *self = next;
        }
    }
}

/// The notification-area icon, its state line and its icons.
struct WinTray {
    tray: TrayIcon,
    state: MenuItem,
    icons: Icons,
    /// The theme of the icon last taken.
    theme: Theme,
    /// The glyph last asked for.
    glyph: Glyph,
    events: mpsc::Receiver<TrayEvent>,
    signals: Signals,
    /// The tooltip text of the newest `show` call, as it was passed to the
    /// tray (cut by `tray_texts`); what `refresh` sets again. `None`
    /// before the first show.
    tooltip: Option<String>,
}

/// Builds the icon. A failure is logged once, as its kind only.
pub(super) fn build_tray(
    labels: &TrayLabels,
    wake: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    let built = build(labels, wake);
    if built.is_err() {
        tracing::warn!("the tray could not be built; closing the window quits");
    }
    built
}

fn build(
    labels: &TrayLabels,
    wake: Box<dyn Fn() + Send + Sync>,
) -> Result<Box<dyn TrayHandle>, NoTray> {
    let icons = Icons::decode().ok_or(NoTray::Failed)?;
    let events = listen(wake);
    let state = MenuItem::new("", false, None);
    let [open, settings, help, quit] = actions(labels);
    let menu = Menu::new();
    let separator = PredefinedMenuItem::separator();
    menu.append_items(&[&state, &separator, &open, &settings, &help, &quit])
        .map_err(|_| NoTray::Failed)?;
    let glyph = Glyph::HollowMask;
    let theme = theme_of(read_taskbar_value());
    // No GUID: Windows ties a GUID icon to the executable's path, and a
    // build moved elsewhere would then fail to add its icon.
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_icon(icons.of(glyph, theme))
        .build()
        .map_err(|_| NoTray::Failed)?;
    Ok(Box::new(WinTray {
        tray,
        state,
        icons,
        theme,
        glyph,
        events,
        signals: Signals::default(),
        tooltip: None,
    }))
}

/// Sets both handlers, before the icon exists: tray-icon keeps its icon
/// handler in a set-once cell that the first event fixes to "none" when
/// no handler was set (`src/lib.rs`, `TRAY_EVENT_HANDLER`). A left click's
/// release and the menu's choices are queued and wake the window; other
/// icon events are dropped.
fn listen(wake: Box<dyn Fn() + Send + Sync>) -> mpsc::Receiver<TrayEvent> {
    let (sender, receiver) = mpsc::channel();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::from(wake);
    let (icon_sender, icon_wake) = (sender.clone(), Arc::clone(&wake));
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let Some(chosen) = click_event(&event) {
            // The receiver goes with the tray; a send after that is moot.
            let _ = icon_sender.send(chosen);
            icon_wake();
        }
    }));
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if let Some(chosen) = event_for(event.id()) {
            let _ = sender.send(chosen);
            wake();
        }
    })));
    receiver
}

impl TrayHandle for WinTray {
    /// Takes when both the icon and the tooltip were set. The menu's line
    /// is not counted: muda does not report the system's answer for it.
    fn show(&mut self, shown: &Shown) -> bool {
        self.glyph = shown.glyph;
        let theme = theme_of(read_taskbar_value());
        let icon = self.tray.set_icon(Some(self.icons.of(shown.glyph, theme)));
        if icon.is_ok() {
            self.theme = theme;
        }
        let (tooltip, line) = tray_texts(&shown.sentence);
        let tip = self.tray.set_tooltip(Some(tooltip));
        // Kept whether or not it took: it is the text `refresh` probes with.
        self.tooltip = Some(tooltip.to_owned());
        self.state.set_text(line);
        let took = icon.is_ok() && tip.is_ok();
        self.signals.observe_show(took);
        took
    }

    fn events(&mut self) -> Vec<TrayEvent> {
        self.events.try_iter().collect()
    }

    /// `Present` while the newest show took and the newest probe since (a
    /// change of the tooltip), if any, was accepted; `Unknown` otherwise.
    /// That is all `Present` rests on here: the shell holds the icon, not
    /// that anyone sees it. An icon in the overflow counts, also one behind
    /// an overflow button the user has switched off, which nobody can
    /// reach. One refusal reads `Unknown` until the next success. The value
    /// is as old as the last refresh, and a close, handled before a pass's
    /// tray work, reads the value of an earlier pass.
    fn presence(&self) -> TrayPresence {
        self.signals.presence()
    }

    /// Follows the taskbar's theme: a changed reading sets the glyph's
    /// other icon, and is recorded only once that took, so a refused one
    /// is set again at the next refresh.
    ///
    /// Then probes: it sets the newest show's tooltip again and records
    /// whether the shell took it (nothing before the first show). This
    /// also writes the newest tooltip again after Explorer returns, since
    /// tray-icon re-adds its icon only with a tooltip whose set succeeded.
    /// A hung Explorer blocks the probe as it blocks a show.
    fn refresh(&mut self) {
        let read = theme_of(read_taskbar_value());
        if read != self.theme {
            let set = self.tray.set_icon(Some(self.icons.of(self.glyph, read)));
            self.theme = next_theme(self.theme, read, set.is_ok());
        }
        if let Some(text) = &self.tooltip {
            let held = self.tray.set_tooltip(Some(text)).is_ok();
            self.signals.observe_probe(held);
        }
    }
}

/// The value of `SystemUsesLightTheme`, or `None` when it cannot be read
/// as a DWORD.
fn read_taskbar_value() -> Option<u32> {
    let subkey = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("SystemUsesLightTheme");
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: both names are locals, NUL-terminated, and outlive the call,
    // which only reads them; `value` is a local of exactly the `size`
    // passed, and `RRF_RT_REG_DWORD` makes the call refuse any value that
    // is not a 4-byte DWORD rather than write more; the type pointer is
    // null, which the call allows.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut value).cast(),
            &raw mut size,
        )
    };
    (status == ERROR_SUCCESS).then_some(value)
}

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

/// `path` as UTF-16 with one NUL at its end, every unit as the system
/// gave it (no lossy step through a string).
fn wide_path(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(iter::once(0))
        .collect()
}

/// The opener thread's body. The argument is built first, on this thread:
/// the folder's check is a file-system call that may block, and nothing
/// is initialised for a folder that is not there.
fn run(address: Address) {
    let file = match address.text() {
        Some(text) => Some(wide(text)),
        // The one address that is not a constant: Garim's own log folder.
        None => super::folder_to_open(crate::log_file::directory()).map(|path| wide_path(&path)),
    };
    let Some(file) = file else {
        tracing::warn!(kind = ?address, "no folder to open");
        return;
    };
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

/// Joins the console of the process that started this one, if it has
/// one, unless standard error is a disk file or a pipe
/// (`super::attach_parent_console` holds the contract).
pub(super) fn attach_parent_console() {
    // SAFETY: `GetStdHandle` takes a constant and returns a value this
    // process already holds; nothing is opened, closed or changed.
    let handle = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    let null_or_invalid = handle.is_null() || handle == INVALID_HANDLE_VALUE;
    let file_type = if null_or_invalid {
        FILE_TYPE_UNKNOWN
    } else {
        // SAFETY: `GetFileType` only asks the system what kind of object
        // the value names, and changes nothing. A left-over value may name
        // nothing (the type is then unknown) or, in principle, another
        // object of this process, whose type the call then answers: that
        // is a stated limit of this test, not something it rules out.
        unsafe { GetFileType(handle) }
    };
    if !joins_console(null_or_invalid, file_type) {
        return;
    }
    // SAFETY: `AttachConsole` takes a process id constant and no pointer.
    // It attaches this process to its parent's console and replaces the
    // process's standard handles with that console's, always, unless the
    // parent passed handles with `STARTF_USESTDHANDLES`, in which case
    // only null ones and console pseudo-handles are replaced (Microsoft,
    // `GetStdHandle`, "Attach/detach behavior"); that is why it is not
    // made when standard error is a file or a pipe. Its failure (no
    // parent console, or already attached) is the ordinary case and is
    // ignored.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Whether Garim joins its parent's console, from what its standard
/// error is at start. A disk file or a pipe means the parent redirected
/// the log (cmd's `2>file` or `2>&1 | findstr`), and joining a console would
/// take it away, since the attach replaces a handle passed without
/// `STARTF_USESTDHANDLES`. A null or invalid value (a plain start from a
/// terminal, a double click), a character device (a console handle,
/// `NUL`) and any other type join the console.
fn joins_console(handle_is_null_or_invalid: bool, file_type: u32) -> bool {
    handle_is_null_or_invalid || !matches!(file_type, FILE_TYPE_DISK | FILE_TYPE_PIPE)
}

/// The show-window event's name: the session's namespace (`Local\`, so
/// another session's Garim is never reached), Garim's identifier, and what
/// the signal means. Readable rather than a bare GUID: nothing depends on
/// its being unguessable, since a taken name is refused.
const SHOW_EVENT: &str = r"Local\me.netwalk.garim.show-window";

/// Asks a Garim that already runs in this session to show its window
/// (`super::ask_running_instance_to_show` holds the contract).
pub(super) fn ask_running_instance_to_show() {
    ask(SHOW_EVENT);
}

/// Opens the event `name` for setting only, sets it, closes it. Any
/// failure (no such event, an object of another kind, access refused) is
/// silent: the start goes on as it would without a running Garim.
fn ask(name: &str) {
    let wide = wide(name);
    // SAFETY: `wide` is a local, NUL-terminated, that outlives the call,
    // which only reads it; the access asked is `EVENT_MODIFY_STATE` alone,
    // and the handle is not inherited.
    let raw = unsafe { OpenEventW(EVENT_MODIFY_STATE, 0, wide.as_ptr()) };
    if raw.is_null() {
        return;
    }
    // SAFETY: `raw` is a non-null handle the call above just returned to
    // this thread; nothing else holds it, so it is taken over once.
    let event = unsafe { OwnedHandle::from_raw_handle(raw) };
    // SAFETY: `event` is open for `EVENT_MODIFY_STATE` and lives across
    // the call, which only signals it. A failure leaves nothing to do.
    unsafe { SetEvent(event.as_raw_handle()) };
}

/// What trying to make the named event answered.
enum Made {
    /// The event is new and this handle is its only one in this process.
    Ours(OwnedHandle),
    /// The name is held: an event that already existed (its handle is
    /// closed again), or an object of another kind or one this process
    /// may not open (`ERROR_INVALID_HANDLE`, `ERROR_ACCESS_DENIED`, the
    /// codes `garim-vcam`'s `TAKEN` also reads as taken).
    Taken,
    /// Any other failure; the watch's thread ends on it.
    Failed,
}

/// Makes the auto-reset event `name`, not signalled, with the default
/// security of this process.
fn make_event(name: &str) -> Made {
    let wide = wide(name);
    // SAFETY: `wide` is a local, NUL-terminated, that outlives the call,
    // which only reads it; null security attributes ask for the default.
    // The last error is cleared first and read right after the call,
    // before anything else can change it: Microsoft documents that the
    // call sets `ERROR_ALREADY_EXISTS` for an existing object, not that it
    // clears an earlier one for a new one.
    let (raw, last) = unsafe {
        SetLastError(0);
        let raw = CreateEventW(null(), 0, 0, wide.as_ptr());
        (raw, GetLastError())
    };
    if raw.is_null() {
        return match last {
            ERROR_ACCESS_DENIED | ERROR_INVALID_HANDLE => Made::Taken,
            _ => Made::Failed,
        };
    }
    // SAFETY: `raw` is a non-null handle the call above just returned to
    // this thread; nothing else holds it, so it is taken over once.
    let event = unsafe { OwnedHandle::from_raw_handle(raw) };
    if last == ERROR_ALREADY_EXISTS {
        // Dropped: the handle is closed and the name stays the other's.
        Made::Taken
    } else {
        Made::Ours(event)
    }
}

/// The unnamed manual-reset event that stops a watch's thread.
fn stop_event() -> Option<OwnedHandle> {
    // SAFETY: every pointer is null (default security, no name); the
    // flags are plain integers (manual reset, not signalled).
    let raw = unsafe { CreateEventW(null(), 1, 0, null()) };
    // SAFETY: a non-null `raw` is a handle the call just returned to this
    // thread; nothing else holds it, so it is taken over once.
    (!raw.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(raw) })
}

/// What a watch's thread reports at its steps; the product passes them to
/// a closure that does nothing, and the tests wait on them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WatchEvent {
    /// A try found the name held.
    Taken,
    /// The event was made; the thread waits on it.
    Made,
    /// The thread ends; the named event's handle, if any, is closed.
    Ended,
}

/// The running Garim's side: a thread that makes the show-window event
/// (trying again while the name is held, ending on any other failure), waits on it and on a stop
/// event, and calls the callback at each signal. Dropping it sets the
/// stop and does not wait: the thread closes the event as it ends.
pub(super) struct ShowWatch {
    /// The stop event; the thread holds a duplicate of it.
    stop: OwnedHandle,
}

impl ShowWatch {
    /// Starts the watch on [`SHOW_EVENT`]. `None` when the stop event, its
    /// duplicate or the thread cannot be made (logged, a kind only).
    pub(super) fn start(opened_again: Box<dyn Fn() + Send>) -> Option<ShowWatch> {
        watch(SHOW_EVENT.to_owned(), opened_again, |_| {})
    }

    /// [`ShowWatch::start`] under a test's own name, with the thread's
    /// steps sent to `events`.
    #[cfg(test)]
    fn start_named(
        name: String,
        opened_again: Box<dyn Fn() + Send>,
        events: mpsc::Sender<WatchEvent>,
    ) -> Option<ShowWatch> {
        watch(name, opened_again, move |event| {
            let _ = events.send(event);
        })
    }
}

impl Drop for ShowWatch {
    fn drop(&mut self) {
        // SAFETY: `self.stop` is the live stop event, owned here until the
        // end of this call; setting it only signals it.
        let set = unsafe { SetEvent(self.stop.as_raw_handle()) };
        if set == 0 {
            tracing::warn!("the show-window watch could not be told to stop");
        }
    }
}

/// Starts the thread on `name`; `report` hears its steps.
fn watch(
    name: String,
    opened_again: Box<dyn Fn() + Send>,
    report: impl Fn(WatchEvent) + Send + 'static,
) -> Option<ShowWatch> {
    let Some(stop) = stop_event() else {
        tracing::warn!(
            kind = "stop event",
            "the show-window watch could not be started"
        );
        return None;
    };
    let Ok(thread_stop) = stop.try_clone() else {
        tracing::warn!(
            kind = "duplicate",
            "the show-window watch could not be started"
        );
        return None;
    };
    let spawned = std::thread::Builder::new()
        .name("garim-show-window".to_owned())
        .spawn(move || {
            if let Some(event) = the_event(&name, &thread_stop, &report) {
                wait_for_signals(event, &thread_stop, &*opened_again);
            }
            report(WatchEvent::Ended);
        });
    match spawned {
        Ok(_) => Some(ShowWatch { stop }),
        Err(_) => {
            tracing::warn!(
                kind = "thread",
                "the show-window watch could not be started"
            );
            None
        }
    }
}

/// Makes the event `name`, trying again while the name is taken; `None`
/// once the stop is set, a wait fails, or the event cannot be made for
/// any other reason (logged once; the watch then ends). The stop is
/// checked before each try and during each pause, so after a stop at
/// most one more try runs (one already past its check), and an event it
/// makes is closed at once by the wait that follows.
fn the_event(name: &str, stop: &OwnedHandle, report: &dyn Fn(WatchEvent)) -> Option<OwnedHandle> {
    let mut taken_said = false;
    let mut tries: u32 = 0;
    loop {
        if signalled_within(stop, Duration::ZERO)? {
            return None;
        }
        match make_event(name) {
            Made::Ours(event) => {
                report(WatchEvent::Made);
                return Some(event);
            }
            Made::Taken => {
                report(WatchEvent::Taken);
                if !taken_said {
                    tracing::warn!("the show-window event's name is taken; trying again");
                    taken_said = true;
                }
            }
            Made::Failed => {
                tracing::warn!("the show-window event could not be made; the watch ends");
                return None;
            }
        }
        tries = tries.saturating_add(1);
        if signalled_within(stop, pause_after(tries))? {
            return None;
        }
    }
}

/// The pause after the `tries`-th failed try to make the event: 50 ms for
/// the first 20 (a Garim that is quitting lets the name go within about
/// the second the one-instance lock waits for it), then a second.
fn pause_after(tries: u32) -> Duration {
    if tries <= 20 {
        Duration::from_millis(50)
    } else {
        Duration::from_secs(1)
    }
}

/// Waits on `handle` for at most `within`: whether it was signalled;
/// `None` when the wait failed (logged, a kind only).
fn signalled_within(handle: &OwnedHandle, within: Duration) -> Option<bool> {
    let milliseconds = u32::try_from(within.as_millis()).unwrap_or(INFINITE - 1);
    // SAFETY: `handle` is a live handle borrowed for the whole call, which
    // only waits on it.
    match unsafe { WaitForSingleObject(handle.as_raw_handle(), milliseconds) } {
        WAIT_OBJECT_0 => Some(true),
        WAIT_TIMEOUT => Some(false),
        _ => {
            tracing::warn!(
                kind = "stop",
                "the show-window watch's wait failed; it ends"
            );
            None
        }
    }
}

/// Waits on the stop and on `event` until the stop is set or a wait
/// fails, calling `opened_again` at each signal of `event`. The stop is
/// index 0: with both set, the call answers the lower index, so the
/// thread ends without a callback. A panic of the callback is caught and
/// logged as one fixed line, and the wait goes on.
fn wait_for_signals(event: OwnedHandle, stop: &OwnedHandle, opened_again: &dyn Fn()) {
    let handles = [stop.as_raw_handle(), event.as_raw_handle()];
    loop {
        // SAFETY: both handles are live for the whole call (`event` is
        // owned by this function, `stop` borrowed), the count is the
        // array's length, and the call only waits on them.
        let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        if woke == WAIT_OBJECT_0 {
            return;
        }
        if woke != WAIT_OBJECT_0 + 1 {
            tracing::warn!(
                kind = "signal",
                "the show-window watch's wait failed; it ends"
            );
            return;
        }
        if catch_unwind(AssertUnwindSafe(opened_again)).is_err() {
            tracing::error!("the show-window callback panicked");
        }
    }
}

/// The update event's side here (`super::UpdateEvent` holds the contract):
/// the event and the thread that waits on it. Dropping it sets the stop
/// and waits for the thread, which closes the event as it ends, so the
/// name is free once the drop returns.
pub(super) struct UpdateWatch {
    stop: OwnedHandle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for UpdateWatch {
    fn drop(&mut self) {
        // SAFETY: `self.stop` is the live stop event, owned here until the
        // end of this call; setting it only signals it.
        let set = unsafe { SetEvent(self.stop.as_raw_handle()) };
        if set == 0 {
            // The thread would never wake: it is left to end with the
            // process rather than waited for.
            tracing::warn!("the update event's thread could not be told to stop");
            return;
        }
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            tracing::error!("the update event's thread panicked");
        }
    }
}

/// Makes the event `name` new (a name any object already holds is
/// refused: Setup must set Garim's own event, never one another program
/// made first) and starts "garim-update-event", which calls `on_signal`
/// once when the event is set and then ends, or ends on the stop.
pub(super) fn update_event(
    name: &str,
    on_signal: Box<dyn Fn() + Send>,
) -> std::io::Result<UpdateWatch> {
    let event = match make_event(name) {
        Made::Ours(event) => event,
        Made::Taken => return Err(std::io::ErrorKind::AlreadyExists.into()),
        Made::Failed => return Err(std::io::Error::other("the update event could not be made")),
    };
    let stop = stop_event().ok_or_else(|| std::io::Error::other("no stop event"))?;
    let thread_stop = stop.try_clone()?;
    let thread = std::thread::Builder::new()
        .name("garim-update-event".to_owned())
        .spawn(move || wait_for_one_signal(&event, &thread_stop, &*on_signal))?;
    Ok(UpdateWatch {
        stop,
        thread: Some(thread),
    })
}

/// Waits on the stop and on `event`; calls `on_signal` once if `event`
/// was set first. The stop is index 0, so with both set nothing is called.
fn wait_for_one_signal(event: &OwnedHandle, stop: &OwnedHandle, on_signal: &dyn Fn()) {
    let handles = [stop.as_raw_handle(), event.as_raw_handle()];
    // SAFETY: both handles are live for the whole call (borrowed from the
    // thread's own values), the count is the array's length, and the call
    // only waits on them.
    let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
    if woke == WAIT_OBJECT_0 + 1 {
        if catch_unwind(AssertUnwindSafe(on_signal)).is_err() {
            tracing::error!("the update event's callback panicked");
        }
    } else if woke != WAIT_OBJECT_0 {
        tracing::warn!("the update event's wait failed; it ends");
    }
}

/// Setup's command line (`super::start_setup` holds the contract), built
/// apart from the start so a test can add its own marker to it.
pub(super) fn setup_command(
    path: &std::path::Path,
    event: &str,
    host_pid: u32,
) -> std::process::Command {
    use std::os::windows::process::CommandExt as _;
    use std::process::Stdio;
    let mut command = std::process::Command::new(path);
    command
        .args(super::SETUP_QUIET)
        .arg(format!("/GARIMUPDATE={event}"))
        .arg(format!("/GARIMHOST={host_pid}"))
        // Not this process's error mode, which `harden` set to keep error
        // reports from holding its memory: Setup is another program.
        .creation_flags(CREATE_DEFAULT_ERROR_MODE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The update directory is not left as Setup's working directory, so
    // nothing holds it open and nothing resolves against it.
    if let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("windir")) {
        command.current_dir(std::path::PathBuf::from(root).join("System32"));
    }
    command
}

/// The longest Program Files path read, in UTF-16 units with its NUL; a
/// longer value is not read.
const PROGRAM_FILES_UNITS: usize = 1024;

/// The 64-bit Program Files folder, from the value `ProgramFilesDir` under
/// `HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion` (the
/// 64-bit view, so an x64 build under emulation on ARM64 reads the same
/// folder as a native one); `None` when it cannot be read as a string that
/// fits, or is not an absolute path.
pub(super) fn program_files_dir() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt as _;
    let subkey = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion");
    let name = wide("ProgramFilesDir");
    let mut buffer = [0u16; PROGRAM_FILES_UNITS];
    let mut size = u32::try_from(size_of_val(&buffer)).ok()?;
    // SAFETY: both names are locals, NUL-terminated, and outlive the call,
    // which only reads them; `buffer` is a local of exactly `size` bytes,
    // and the call writes at most that many (it answers `ERROR_MORE_DATA`
    // rather than write more); `RRF_RT_REG_SZ` refuses any value that is
    // not a string; the type pointer is null, which the call allows.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &raw mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let written = buffer.get(..size as usize / 2)?;
    let units = written.split(|unit| *unit == 0).next()?;
    let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(units));
    path.is_absolute().then_some(path)
}

/// One look at the current session for the lock watch: locked, unlocked,
/// or no answer (the call failed, or its reply was short, of another
/// level, or neither locked nor unlocked).
pub(super) fn session_reading() -> Reading {
    match session_reply() {
        Some(Reply {
            fields: Some((level, flags)),
            ..
        }) => reading_of(level, flags),
        _ => Reading::NoAnswer,
    }
}

/// What one successful query returned: the reply's length, and its level
/// and lock flags when the reply was long enough to hold them.
struct Reply {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "only the Windows-only test of the real call reads it"
        )
    )]
    length: u32,
    fields: Option<(u32, u32)>,
}

/// Asks the session service for the current session's `WTSINFOEXW`; `None`
/// when the call fails or returns no buffer. The buffer is freed before
/// this returns, whenever the call succeeded and returned one. A failed
/// call's out-pointer is not touched: Microsoft documents the free only
/// for a successful call's buffer, so at worst that leaks something the
/// documentation does not say exists, never frees a value the call did
/// not promise.
fn session_reply() -> Option<Reply> {
    let mut buffer: PWSTR = null_mut();
    let mut length = 0u32;
    // SAFETY: the two out-pointers are locals that outlive the call, which
    // writes a buffer pointer and a byte count through them; the server
    // handle and the session id are the documented constants for this
    // machine and the calling process's session; the class is a constant.
    let done = unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &raw mut buffer,
            &raw mut length,
        )
    };
    if done == 0 || buffer.is_null() {
        return None;
    }
    let full = length as usize >= size_of::<WTSINFOEXW>();
    let fields = full.then(|| {
        let reply = buffer.cast::<WTSINFOEXW>().cast_const();
        // SAFETY: `buffer` is the non-null reply of a successful call and
        // holds at least `size_of::<WTSINFOEXW>()` bytes (checked above),
        // so both fields lie inside it. They are read through raw places,
        // never a reference, each by an unaligned read: the reply's
        // alignment is not documented and its pointer type is `*mut u16`.
        // Both are plain integers, so any bits are a valid value whatever
        // level the reply is; only `reading_of` gives them a meaning.
        unsafe {
            (
                (&raw const (*reply).Level).read_unaligned(),
                (&raw const (*reply).Data.WTSInfoExLevel1.SessionFlags).read_unaligned(),
            )
        }
    });
    // SAFETY: the call succeeded, so `buffer` is the buffer it returned,
    // which Microsoft documents is freed with `WTSFreeMemory`; it is freed
    // once, here, and only copies (`fields`) are used afterwards.
    unsafe { WTSFreeMemory(buffer.cast()) };
    Some(Reply {
        length,
        fields: fields.map(|(level, flags)| (level, flags.cast_unsigned())),
    })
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
        assert!(!station_is_visible(Some(!VISIBLE)));
    }

    #[test]
    fn presence_is_unknown_until_a_show_took() {
        let mut signals = Signals::default();
        assert_eq!(signals.presence(), TrayPresence::Unknown);
        signals.observe_show(true);
        assert_eq!(signals.presence(), TrayPresence::Present);
    }

    #[test]
    fn a_show_that_did_not_take_reads_unknown_even_after_a_good_probe() {
        let mut signals = Signals::default();
        signals.observe_show(false);
        assert_eq!(signals.presence(), TrayPresence::Unknown);
        signals.observe_probe(true);
        assert_eq!(signals.presence(), TrayPresence::Unknown);
    }

    #[test]
    fn a_refused_probe_reads_unknown_until_the_next_success() {
        let mut signals = Signals::default();
        signals.observe_show(true);
        signals.observe_probe(false);
        assert_eq!(signals.presence(), TrayPresence::Unknown);
        signals.observe_probe(true);
        assert_eq!(signals.presence(), TrayPresence::Present);
        signals.observe_probe(false);
        signals.observe_show(true);
        assert_eq!(signals.presence(), TrayPresence::Present);
    }

    #[test]
    fn a_probe_accepted_after_a_refused_show_is_still_unknown() {
        let mut signals = Signals::default();
        signals.observe_show(true);
        signals.observe_probe(true);
        assert_eq!(signals.presence(), TrayPresence::Present, "premise");
        signals.observe_show(false);
        assert_eq!(signals.presence(), TrayPresence::Unknown);
        signals.observe_probe(true);
        assert_eq!(signals.presence(), TrayPresence::Unknown);
    }

    /// One line per change, carrying the two booleans; no line while
    /// nothing changes.
    #[test]
    fn the_signals_are_logged_once_per_change() {
        let mut signals = Signals::default();
        let first = crate::test_log::captured(|| signals.observe_show(true));
        assert!(first.contains("tray icon observed"), "{first}");
        assert!(first.contains("took=Some(true)"), "{first}");
        assert!(first.contains("held=Some(true)"), "{first}");
        let same = crate::test_log::captured(|| {
            signals.observe_show(true);
            signals.observe_probe(true);
        });
        assert!(same.is_empty(), "{same}");
        let refused = crate::test_log::captured(|| signals.observe_probe(false));
        assert!(refused.contains("took=Some(true)"), "{refused}");
        assert!(refused.contains("held=Some(false)"), "{refused}");
        assert_eq!(refused.lines().count(), 1, "{refused}");
        let mut fresh = Signals::default();
        let failed = crate::test_log::captured(|| fresh.observe_show(false));
        assert!(failed.contains("took=Some(false)"), "{failed}");
        assert!(failed.contains("held=Some(false)"), "{failed}");
    }

    /// `show` and `refresh` feed the signals, and `refresh` probes with the
    /// tooltip rather than the icon's rectangle; `show` keeps that tooltip,
    /// without which `refresh` would never probe and the presence would
    /// stay as the last show left it. Read from the source before the test
    /// module, by lines, with either line ending; the needles are assembled
    /// with `concat!` so this test's own text does not count.
    #[test]
    fn show_and_refresh_feed_the_signals() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("windows.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let lines: Vec<&str> = text.lines().collect();
            let end = lines
                .iter()
                .position(|l| *l == concat!("#[cfg(", "test)]"))
                .unwrap_or(lines.len());
            let lines = &lines[..end];
            let body = |head: &str| -> String {
                let impl_line = concat!("impl TrayHandle for ", "WinTray {");
                let Some(from) = lines.iter().position(|l| *l == impl_line) else {
                    panic!("windows.rs has no line `{impl_line}`");
                };
                let Some(start) = lines[from..].iter().position(|l| l.starts_with(head)) else {
                    panic!("the impl has no line starting with `{head}`");
                };
                let start = from + start;
                let Some(length) = lines[start..].iter().position(|l| *l == "    }") else {
                    panic!("`{head}` has no line that is exactly four spaces and `}}`");
                };
                lines[start..start + length].join("\n")
            };
            let refresh = body(concat!("    fn ", "refresh("));
            assert!(refresh.contains(concat!("set_tooltip", "(")), "{refresh}");
            assert!(
                refresh.contains(concat!("set_tooltip", "(Some(text)).is_ok()")),
                "{refresh}"
            );
            assert!(refresh.contains(concat!("observe_probe", "(")), "{refresh}");
            assert!(!refresh.contains(concat!("rect", "(")), "{refresh}");
            let show = body(concat!("    fn ", "show("));
            assert!(show.contains(concat!("observe_show", "(took)")), "{show}");
            // A show takes only when both the icon and the tooltip did.
            assert!(
                show.contains(concat!("let took = icon.is_ok()", " && tip.is_ok();")),
                "{show}"
            );
            assert!(show.contains(concat!("self.tooltip", " = Some(")), "{show}");
            let presence = body(concat!("    fn ", "presence("));
            assert!(
                presence.contains(concat!("signals", ".presence()")),
                "{presence}"
            );
        }
    }

    /// The real call, twice (the first reply was freed and a second one is
    /// made): it succeeds with a level-1 reply at least the struct's
    /// length. The flags are not asserted: a runner's session state is
    /// not the test's to assume.
    #[test]
    fn the_session_answers_with_a_full_level_one_buffer() {
        for _ in 0..2 {
            let reply = session_reply().expect("the session service answers");
            assert!(
                reply.length as usize >= size_of::<WTSINFOEXW>(),
                "{}",
                reply.length
            );
            assert_eq!(reply.fields.map(|(level, _)| level), Some(1));
        }
    }

    /// Pure: catches a version that treats every open handle as a
    /// redirect (a console or `NUL` would lose the terminal's log), and
    /// one that never or always attaches.
    #[test]
    fn the_console_is_joined_unless_standard_error_is_a_file_or_pipe() {
        use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, FILE_TYPE_REMOTE};
        let types = [
            FILE_TYPE_UNKNOWN,
            FILE_TYPE_DISK,
            FILE_TYPE_CHAR,
            FILE_TYPE_PIPE,
            FILE_TYPE_REMOTE,
        ];
        for file_type in types {
            assert!(joins_console(true, file_type), "{file_type}");
        }
        assert!(joins_console(false, FILE_TYPE_UNKNOWN));
        assert!(joins_console(false, FILE_TYPE_CHAR));
        assert!(joins_console(false, FILE_TYPE_REMOTE));
        assert!(!joins_console(false, FILE_TYPE_DISK));
        assert!(!joins_console(false, FILE_TYPE_PIPE));
    }

    #[test]
    fn the_wide_address_ends_in_one_nul_and_round_trips() {
        let addresses = [
            Address::Homepage,
            Address::Email,
            Address::Github,
            Address::Releases,
            Address::CameraSettings,
            Address::CameraExtensionSettings,
        ];
        for address in addresses {
            let text = address.text().unwrap();
            let built = wide(text);
            assert_eq!(built.last(), Some(&0), "{text}");
            assert_eq!(built.iter().filter(|unit| **unit == 0).count(), 1, "{text}");
            let back = String::from_utf16(&built[..built.len() - 1]);
            assert_eq!(back.ok().as_deref(), Some(text));
        }
        assert_eq!(String::from_utf16(&OPEN[..4]).ok().as_deref(), Some("open"));
    }

    #[test]
    fn the_wide_folder_ends_in_one_nul_and_round_trips() {
        use std::os::windows::ffi::OsStringExt as _;
        let path = Path::new(r"C:\Users\가림 Ünïcode\AppData\Roaming\garim\logs");
        let built = wide_path(path);
        assert_eq!(built.last(), Some(&0));
        assert_eq!(built.iter().filter(|unit| **unit == 0).count(), 1);
        let back = std::ffi::OsString::from_wide(&built[..built.len() - 1]);
        assert_eq!(Path::new(&back), path);
    }

    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;
    use windows_sys::Win32::System::Threading::CreateMutexW;

    /// How long a test waits for something a watch's thread does. Far
    /// above what it takes; reached only when the watch is wrong.
    const BOUND: Duration = Duration::from_secs(10);

    /// A name no other test and no running Garim uses: this process's id
    /// and a counter, in the session's namespace.
    fn unique() -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        format!(r"Local\me.netwalk.garim.test-{}-{n}", std::process::id())
    }

    /// A watch on `name`, its steps, and one message per callback.
    fn watched(name: &str) -> (ShowWatch, mpsc::Receiver<WatchEvent>, mpsc::Receiver<()>) {
        let (events, steps) = mpsc::channel();
        let (call, calls) = mpsc::channel();
        let opened_again = Box::new(move || {
            let _ = call.send(());
        });
        let watch = ShowWatch::start_named(name.to_owned(), opened_again, events);
        (watch.expect("a watch"), steps, calls)
    }

    /// Waits, within [`BOUND`] in all, until the thread reports `wanted`;
    /// other steps on the way are passed over.
    fn wait_for(steps: &mpsc::Receiver<WatchEvent>, wanted: WatchEvent) {
        let deadline = Instant::now() + BOUND;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match steps.recv_timeout(left) {
                Ok(step) if step == wanted => return,
                Ok(_) => {}
                Err(error) => panic!("no {wanted:?}: {error:?}"),
            }
        }
    }

    /// An event the test makes itself under `name`.
    fn an_event(name: &str) -> OwnedHandle {
        match make_event(name) {
            Made::Ours(event) => event,
            Made::Taken => panic!("the test's name is taken"),
            Made::Failed => panic!("the test's event could not be made"),
        }
    }

    /// A mutex the test makes under `name`, not owned.
    fn a_mutex(name: &str) -> OwnedHandle {
        let wide = wide(name);
        // SAFETY: `wide` is a local, NUL-terminated, that outlives the
        // call; null security attributes ask for the default.
        let raw = unsafe { CreateMutexW(null(), 0, wide.as_ptr()) };
        assert!(!raw.is_null(), "the test's mutex could not be made");
        // SAFETY: a non-null handle the call just returned; taken once.
        unsafe { OwnedHandle::from_raw_handle(raw) }
    }

    #[test]
    fn a_set_event_runs_the_callback_once() {
        let name = unique();
        let (watch, steps, calls) = watched(&name);
        wait_for(&steps, WatchEvent::Made);
        ask(&name);
        assert_eq!(calls.recv_timeout(BOUND), Ok(()));
        drop(watch);
        wait_for(&steps, WatchEvent::Ended);
        assert_eq!(calls.try_iter().count(), 0);
    }

    /// An auto-reset event set again before the thread woke is one
    /// signal, so `n` sets give at least one call and at most `n`.
    #[test]
    fn n_sets_run_the_callback_between_one_and_n_times() {
        const N: usize = 5;
        let name = unique();
        let (watch, steps, calls) = watched(&name);
        wait_for(&steps, WatchEvent::Made);
        for _ in 0..N {
            ask(&name);
        }
        assert_eq!(calls.recv_timeout(BOUND), Ok(()));
        drop(watch);
        wait_for(&steps, WatchEvent::Ended);
        // One call was taken above.
        let more = calls.try_iter().count();
        assert!(more < N, "{more} more calls");
    }

    /// The test's own event holds the name: the watch does not take it
    /// over, a set reaches the test's event and calls nothing.
    #[test]
    fn a_name_taken_by_another_event_is_not_trusted() {
        let name = unique();
        let held = an_event(&name);
        let (watch, steps, calls) = watched(&name);
        wait_for(&steps, WatchEvent::Taken);
        ask(&name);
        assert_eq!(signalled_within(&held, Duration::ZERO), Some(true));
        drop(watch);
        wait_for(&steps, WatchEvent::Ended);
        assert_eq!(calls.try_iter().count(), 0);
    }

    /// An object of another kind under the name: the create fails with
    /// `ERROR_INVALID_HANDLE`, which is a taken name, not a failure.
    #[test]
    fn a_name_taken_by_a_mutex_is_not_trusted() {
        let name = unique();
        let _held = a_mutex(&name);
        assert!(matches!(make_event(&name), Made::Taken));
        let (watch, steps, calls) = watched(&name);
        wait_for(&steps, WatchEvent::Taken);
        drop(watch);
        wait_for(&steps, WatchEvent::Ended);
        assert_eq!(calls.try_iter().count(), 0);
    }

    #[test]
    fn a_taken_name_is_made_once_it_is_free() {
        let name = unique();
        let held = an_event(&name);
        let (watch, steps, calls) = watched(&name);
        wait_for(&steps, WatchEvent::Taken);
        drop(held);
        wait_for(&steps, WatchEvent::Made);
        ask(&name);
        assert_eq!(calls.recv_timeout(BOUND), Ok(()));
        drop(watch);
    }

    #[test]
    fn dropping_the_watch_frees_the_name() {
        let name = unique();
        let (watch, steps, _calls) = watched(&name);
        wait_for(&steps, WatchEvent::Made);
        drop(watch);
        wait_for(&steps, WatchEvent::Ended);
        assert!(matches!(make_event(&name), Made::Ours(_)));
    }

    /// The thread ends while the name is still held (the stop is checked
    /// in the first phase too), and it made nothing on its way out.
    #[test]
    fn a_drop_while_the_name_is_taken_ends_the_thread() {
        let name = unique();
        let held = an_event(&name);
        let (watch, steps, _calls) = watched(&name);
        wait_for(&steps, WatchEvent::Taken);
        drop(watch);
        wait_for(&steps, WatchEvent::Ended);
        drop(held);
        assert!(matches!(make_event(&name), Made::Ours(_)));
    }

    /// The ask makes nothing: the name is still free afterwards.
    #[test]
    fn asking_with_no_event_does_nothing() {
        let name = unique();
        ask(&name);
        assert!(matches!(make_event(&name), Made::Ours(_)));
    }

    #[test]
    fn asking_a_name_held_by_a_mutex_does_nothing() {
        let name = unique();
        let _held = a_mutex(&name);
        // Returns without a panic and leaves the mutex holding the name.
        ask(&name);
        assert!(matches!(make_event(&name), Made::Taken));
    }

    #[test]
    fn a_callback_that_panics_does_not_end_the_watch() {
        let name = unique();
        let (events, steps) = mpsc::channel();
        let (call, calls) = mpsc::channel();
        let made = AtomicU32::new(0);
        let opened_again = Box::new(move || {
            let _ = call.send(());
            assert!(
                made.fetch_add(1, Ordering::SeqCst) > 0,
                "the first call panics"
            );
        });
        let watch = ShowWatch::start_named(name.clone(), opened_again, events).expect("a watch");
        wait_for(&steps, WatchEvent::Made);
        ask(&name);
        assert_eq!(calls.recv_timeout(BOUND), Ok(()));
        ask(&name);
        assert_eq!(calls.recv_timeout(BOUND), Ok(()));
        drop(watch);
    }

    #[test]
    fn the_real_name_is_in_the_sessions_namespace() {
        assert!(SHOW_EVENT.starts_with(r"Local\"), "{SHOW_EVENT}");
        assert_eq!(SHOW_EVENT, r"Local\me.netwalk.garim.show-window");
    }

    #[test]
    fn the_pauses_are_short_at_first_then_a_second() {
        for tries in [1, 2, 20] {
            assert_eq!(pause_after(tries), Duration::from_millis(50), "{tries}");
        }
        for tries in [21, 22, 1000, u32::MAX] {
            assert_eq!(pause_after(tries), Duration::from_secs(1), "{tries}");
        }
    }

    use std::io;

    /// An update event on `name` with one message per callback.
    fn update_watched(name: &str) -> io::Result<(UpdateWatch, mpsc::Receiver<()>)> {
        let (call, calls) = mpsc::channel();
        let on_signal = Box::new(move || {
            let _ = call.send(());
        });
        update_event(name, on_signal).map(|watch| (watch, calls))
    }

    #[test]
    fn the_update_event_is_made_new_and_a_taken_name_is_refused() {
        let name = unique();
        let held = an_event(&name);
        let refused = update_watched(&name).err().map(|error| error.kind());
        assert_eq!(refused, Some(io::ErrorKind::AlreadyExists));
        drop(held);
        let (first, _calls) = update_watched(&name).expect("a free name is made");
        let again = update_watched(&name).err().map(|error| error.kind());
        assert_eq!(again, Some(io::ErrorKind::AlreadyExists));
        drop(first);
        let _mutex = a_mutex(&name);
        assert!(update_watched(&name).is_err());
    }

    #[test]
    fn a_set_update_event_runs_the_callback_once() {
        let name = unique();
        let (watch, calls) = update_watched(&name).expect("an update event");
        ask(&name);
        assert_eq!(calls.recv_timeout(BOUND), Ok(()));
        ask(&name);
        drop(watch);
        assert_eq!(calls.try_iter().count(), 0);
    }

    #[test]
    fn dropping_the_update_event_frees_the_name() {
        let name = unique();
        let (watch, _calls) = update_watched(&name).expect("an update event");
        drop(watch);
        assert!(matches!(make_event(&name), Made::Ours(_)));
    }

    #[test]
    fn two_update_events_have_different_names() {
        let first = super::super::make_update_event(Box::new(|| {})).expect("an update event");
        let second = super::super::make_update_event(Box::new(|| {})).expect("an update event");
        assert_ne!(first.name(), second.name());
        // Each name is held while its event lives.
        assert!(matches!(make_event(first.name()), Made::Taken));
        assert!(matches!(make_event(second.name()), Made::Taken));
    }

    /// A Setup file held open as the Setup thread holds it (reading shared,
    /// nothing else) can still be started, and waited for.
    #[test]
    fn a_held_setup_file_can_still_be_started() {
        let scratch = crate::instance::tests::Scratch::new("held-start");
        std::fs::create_dir_all(scratch.dir()).expect("the scratch");
        let copy = scratch.dir().join("Garim-setup-copy.exe");
        let exe = std::env::current_exe().expect("the test binary");
        std::fs::copy(&exe, &copy).expect("a copy");
        let held = super::super::open_held(&copy).expect("held");
        // The hold is in force: a write-open is a sharing violation.
        let write = std::fs::OpenOptions::new().write(true).open(&copy);
        assert_eq!(write.err().and_then(|error| error.raw_os_error()), Some(32));
        let output = setup_command(&copy, r"Local\me.netwalk.garim.update-held", 1)
            .arg("--exact")
            .arg("platform::windows::tests::setup_gets_its_five_arguments_in_order_each_as_one")
            .env(ARGUMENTS_MARKER, "1")
            .stderr(std::process::Stdio::piped())
            .output()
            .expect("the held file starts");
        assert!(output.status.success(), "{:?}", output.status);
        drop(held);
    }

    /// Set in the environment of the copy of this test binary that
    /// [`setup_gets_its_five_arguments_in_order_each_as_one`] starts.
    const ARGUMENTS_MARKER: &str = "GARIM_TEST_PRINT_SETUP_ARGUMENTS";

    /// Starts this test binary again with Setup's command line and this
    /// test's name: the copy, seeing the marker, writes its arguments (each
    /// ended by a NUL) to standard error, which libtest leaves alone, and
    /// returns; libtest reads the five as filters that match no test.
    #[test]
    fn setup_gets_its_five_arguments_in_order_each_as_one() {
        use std::io::Write as _;
        if std::env::var_os(ARGUMENTS_MARKER).is_some() {
            let mut out = std::io::stderr();
            for argument in std::env::args().skip(1) {
                let _ = out.write_all(argument.as_bytes());
                let _ = out.write_all(b"\0");
            }
            let _ = out.flush();
            return;
        }
        let event = r"Local\me.netwalk.garim.update-with space";
        let exe = std::env::current_exe().expect("the test binary");
        let output = setup_command(&exe, event, 4321)
            .arg("--exact")
            .arg("platform::windows::tests::setup_gets_its_five_arguments_in_order_each_as_one")
            .env(ARGUMENTS_MARKER, "1")
            .stderr(std::process::Stdio::piped())
            .output()
            .expect("the copy runs");
        let text = String::from_utf8(output.stderr).expect("UTF-8");
        let arguments: Vec<&str> = text.split('\0').collect();
        assert_eq!(
            arguments.get(..5),
            Some(
                &[
                    "/SILENT",
                    "/SUPPRESSMSGBOXES",
                    "/NORESTART",
                    r"/GARIMUPDATE=Local\me.netwalk.garim.update-with space",
                    "/GARIMHOST=4321",
                ][..]
            ),
            "{text:?}"
        );
    }
}
