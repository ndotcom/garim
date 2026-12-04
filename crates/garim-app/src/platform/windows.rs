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
//! - Windows does not tell whether the icon is on screen in a way Garim
//!   can trust, so the presence is `Unknown` and closing the window
//!   quits. What can be seen (whether the last show took, whether the
//!   shell reports the icon's place) is logged as two booleans when it
//!   changes.
//!
//! The address opener: one `ShellExecuteW` with the "open" verb,
//! between `CoInitializeEx` and `CoUninitialize`, on a short-lived thread
//! of its own for each address (the fifth `unsafe` exception); and the
//! message box, shown only on a visible window station (the sixth).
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
//! `AttachConsole` with `ATTACH_PARENT_PROCESS`, its result ignored.

use std::iter;
use std::ptr::null_mut;
use std::sync::{Arc, mpsc};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows_sys::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW,
    WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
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

/// What was last observed of the icon, logged when it changes: whether
/// the last show took, and whether the shell reported the icon's place.
/// Two optional booleans ("not yet seen" is logged as none) under a fixed
/// message, and nothing else, never the sentence.
#[derive(Default)]
struct Signals {
    took: Option<bool>,
    rect: Option<bool>,
}

impl Signals {
    fn observe(&mut self, took: Option<bool>, rect: Option<bool>) {
        let next = Signals {
            took: took.or(self.took),
            rect: rect.or(self.rect),
        };
        if (next.took, next.rect) != (self.took, self.rect) {
            tracing::info!(took = ?next.took, rect = ?next.rect, "tray icon observed");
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
    let [open, settings, quit] = actions(labels);
    let menu = Menu::new();
    let separator = PredefinedMenuItem::separator();
    menu.append_items(&[&state, &separator, &open, &settings, &quit])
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
        self.state.set_text(line);
        let took = icon.is_ok() && tip.is_ok();
        self.signals.observe(Some(took), None);
        took
    }

    fn events(&mut self) -> Vec<TrayEvent> {
        self.events.try_iter().collect()
    }

    fn presence(&self) -> TrayPresence {
        TrayPresence::Unknown
    }

    /// Follows the taskbar's theme: a changed reading sets the glyph's
    /// other icon, and is recorded only once that took, so a refused one
    /// is set again at the next refresh.
    fn refresh(&mut self) {
        let read = theme_of(read_taskbar_value());
        if read != self.theme {
            let set = self.tray.set_icon(Some(self.icons.of(self.glyph, read)));
            self.theme = next_theme(self.theme, read, set.is_ok());
        }
        self.signals.observe(None, Some(self.tray.rect().is_some()));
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

/// Joins the console of the process that started this one, if it has
/// one (`super::attach_parent_console` holds the contract).
pub(super) fn attach_parent_console() {
    // SAFETY: `AttachConsole` takes a process id constant and touches
    // only this process's console attachment and, where they were
    // null or console pseudo-handles, its standard handles; no pointer
    // is passed. Its failure (no parent console, or already attached)
    // is the ordinary case and is ignored.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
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

    /// One line per change, carrying the two booleans; no line while
    /// nothing changes.
    #[test]
    fn the_signals_are_logged_once_per_change() {
        let mut signals = Signals::default();
        let first = crate::test_log::captured(|| signals.observe(Some(true), None));
        assert!(first.contains("tray icon observed"), "{first}");
        assert!(first.contains("took=Some(true)"), "{first}");
        assert!(first.contains("rect=None"), "{first}");
        let same = crate::test_log::captured(|| {
            signals.observe(Some(true), None);
            signals.observe(None, None);
        });
        assert!(same.is_empty(), "{same}");
        let rect = crate::test_log::captured(|| signals.observe(None, Some(false)));
        assert!(rect.contains("took=Some(true)"), "{rect}");
        assert!(rect.contains("rect=Some(false)"), "{rect}");
        assert_eq!(rect.lines().count(), 1, "{rect}");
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

    #[test]
    fn the_wide_address_ends_in_one_nul_and_round_trips() {
        for address in [Address::Homepage, Address::Email, Address::CameraSettings] {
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
