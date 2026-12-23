// SPDX-License-Identifier: GPL-3.0-or-later
//! A measuring window, on a measuring branch that never merges: with
//! `GARIM_MEASURE_BARE=1`, `main` opens this eframe window from the same
//! executable instead of Garim, as the control of a measurement of what
//! holds the interface thread. It has Garim's viewport in its opaque form,
//! Garim's app name and theme, one label and a repaint request at the
//! tray's poll period, and nothing else of Garim's: no tray, keeper,
//! settings, lock, updater, waker, lock watch, reopen hook, camera,
//! network, thread or file. The title and the label are measuring words,
//! not translated, because this window never reaches a user.

use std::process::ExitCode;
use std::time::Duration;

use crate::i18n::{Locale, Strings};
use crate::platform;
use crate::platform::System;
use crate::theme;
use crate::window::chrome;

/// The repaint asked on every logic pass: the same number as the window's
/// `TRAY_POLL`, so the bare window wakes as often as Garim's still window
/// does. Written out rather than imported to keep this file's reach into
/// Garim to the viewport, the theme and the shadow call.
const REPAINT: Duration = Duration::from_millis(500);

/// Whether the measuring build was asked for the bare window: true only
/// when `GARIM_MEASURE_BARE` is exactly "1"; a value that is not Unicode is
/// off. Never fails.
pub fn asked() -> bool {
    let value = std::env::var_os("GARIM_MEASURE_BARE").and_then(|value| value.into_string().ok());
    asked_from(value.as_deref())
}

/// The switch from the variable's text: on only for exactly "1", so a
/// stray value measures nothing.
fn asked_from(value: Option<&str>) -> bool {
    value == Some("1")
}

/// How the bare window gets its icon: a measuring switch, to tell which
/// way of setting it a Windows shell keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BareIcon {
    /// The window as built: eframe sets the viewport's icon.
    Eframe,
    /// One icon from the executable's icon group, for both sizes.
    Resource,
    /// Two icons from the executable's icon group, one per size.
    Two,
    /// One icon from the 32 px picture's pixels, for both sizes.
    Pixels,
    /// No icon set at all.
    NoIcon,
}

/// The icon mode `GARIM_MEASURE_BARE_ICON` asks for; a value that is not
/// Unicode, like any word not known, is `Eframe`. Never fails.
fn icon_asked() -> BareIcon {
    let value =
        std::env::var_os("GARIM_MEASURE_BARE_ICON").and_then(|value| value.into_string().ok());
    icon_from(value.as_deref())
}

/// The mode from the variable's text: one of four exact words, else
/// `Eframe`, so a stray value measures the window as built.
fn icon_from(value: Option<&str>) -> BareIcon {
    match value {
        Some("resource") => BareIcon::Resource,
        Some("two") => BareIcon::Two,
        Some("pixels") => BareIcon::Pixels,
        Some("none") => BareIcon::NoIcon,
        _ => BareIcon::Eframe,
    }
}

/// The mode's fixed word, for the log.
fn word(mode: BareIcon) -> &'static str {
    match mode {
        BareIcon::Eframe => "eframe",
        BareIcon::Resource => "resource",
        BareIcon::Two => "two",
        BareIcon::Pixels => "pixels",
        BareIcon::NoIcon => "none",
    }
}

/// Opens the bare window and returns when it closes: `SUCCESS` then, and
/// `FAILURE` when eframe could not open or run it (logged in fixed words,
/// without eframe's text, which may name a system library).
pub fn run() -> ExitCode {
    tracing::info!("measure: bare window");
    let mode = icon_asked();
    tracing::info!(icon = word(mode), "measure: bare icon");
    let opened = eframe::run_native(
        chrome::APP_ID,
        options(platform::SYSTEM, mode),
        Box::new(move |cc| {
            // Garim's creator order: the theme, then the shadow call; the
            // icon last, before the window's first frame.
            theme::apply(&cc.egui_ctx, egui::Theme::Light, None);
            platform::clear_undecorated_shadow(cc);
            platform::set_bare_icon(cc, mode);
            Ok(Box::new(Bare))
        }),
    );
    match opened {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => {
            tracing::error!("measure: bare window failed");
            ExitCode::FAILURE
        }
    }
}

/// Garim's viewport for `system` in its opaque form with the title alone
/// changed, and Garim's window options but for the measuring switches.
/// For every icon mode but `Eframe` the viewport's icon is an empty one:
/// eframe then sets none, so only `platform::set_bare_icon` sets it (with
/// no icon at all eframe would put in its own).
fn options(system: System, mode: BareIcon) -> eframe::NativeOptions {
    let viewport =
        chrome::viewport(system, &Strings::new(Locale::En), true).with_title("Garim bare");
    let viewport = match mode {
        BareIcon::Eframe => viewport,
        _ => viewport.with_icon(egui::IconData::default()),
    };
    eframe::NativeOptions {
        viewport,
        persist_window: false,
        system_font_fallback: false,
        ..eframe::NativeOptions::default()
    }
}

/// The bare app: one label, and a repaint asked in `logic`, which a
/// minimised window still runs, as Garim asks for its own.
struct Bare;

impl eframe::App for Bare {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(REPAINT);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.label("bare");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::App as _;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn the_switch_is_on_only_for_1() {
        for off in [None, Some(""), Some("0"), Some("true")] {
            assert!(!asked_from(off), "{off:?}");
        }
        assert!(asked_from(Some("1")));
    }

    #[test]
    fn the_icon_mode_is_one_of_four_words_or_eframe() {
        for (word, mode) in [
            ("resource", BareIcon::Resource),
            ("two", BareIcon::Two),
            ("pixels", BareIcon::Pixels),
            ("none", BareIcon::NoIcon),
        ] {
            assert_eq!(icon_from(Some(word)), mode, "{word}");
        }
        for other in [
            Some(""),
            Some("Resource"),
            Some("resource "),
            Some("eframe"),
            None,
        ] {
            assert_eq!(icon_from(other), BareIcon::Eframe, "{other:?}");
        }
    }

    /// An empty icon, never none: with none eframe would put in its own.
    #[test]
    fn every_mode_but_eframe_gives_the_viewport_an_empty_icon() {
        let built = options(System::Windows, BareIcon::Eframe).viewport.icon;
        assert!(!built.expect("an icon").rgba.is_empty());
        for mode in [
            BareIcon::Resource,
            BareIcon::Two,
            BareIcon::Pixels,
            BareIcon::NoIcon,
        ] {
            let icon = options(System::Windows, mode).viewport.icon;
            assert!(icon.expect("an icon").rgba.is_empty(), "{mode:?}");
        }
    }

    #[test]
    fn the_bare_viewport_is_garims_opaque_form() {
        for system in [System::Windows, System::Linux] {
            let viewport = options(system, BareIcon::Eframe).viewport;
            assert_eq!(viewport.decorations, Some(true), "{system:?}");
            assert_eq!(viewport.transparent, Some(false), "{system:?}");
            assert_eq!(viewport.title.as_deref(), Some("Garim bare"), "{system:?}");
        }
        // macOS's viewport ignores the opaque switch: only the title is ours.
        let viewport = options(System::Macos, BareIcon::Eframe).viewport;
        assert_eq!(viewport.title.as_deref(), Some("Garim bare"));
    }

    #[test]
    fn a_logic_only_pass_asks_for_the_repaint() {
        let ctx = egui::Context::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        ctx.set_repaint_observer(move |info| sink.lock().expect("the list").push(info.delay));
        let _ = ctx.run_logic(&egui::RawInput::default(), |c| {
            Bare.logic(c, &mut eframe::Frame::_new_kittest());
        });
        let seen = seen.lock().expect("the list");
        assert!(seen.contains(&Duration::from_millis(500)), "{seen:?}");
    }
}
