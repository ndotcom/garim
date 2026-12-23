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

/// Opens the bare window and returns when it closes: `SUCCESS` then, and
/// `FAILURE` when eframe could not open or run it (logged in fixed words,
/// without eframe's text, which may name a system library).
pub fn run() -> ExitCode {
    tracing::info!("measure: bare window");
    let opened = eframe::run_native(
        chrome::APP_ID,
        options(platform::SYSTEM),
        Box::new(|cc| {
            // Garim's creator order: the theme, then the shadow call.
            theme::apply(&cc.egui_ctx, egui::Theme::Light, None);
            platform::clear_undecorated_shadow(cc);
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
fn options(system: System) -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: chrome::viewport(system, &Strings::new(Locale::En), true)
            .with_title("Garim bare"),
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
    fn the_bare_viewport_is_garims_opaque_form() {
        for system in [System::Windows, System::Linux] {
            let viewport = options(system).viewport;
            assert_eq!(viewport.decorations, Some(true), "{system:?}");
            assert_eq!(viewport.transparent, Some(false), "{system:?}");
            assert_eq!(viewport.title.as_deref(), Some("Garim bare"), "{system:?}");
        }
        // macOS's viewport ignores the opaque switch: only the title is ours.
        let viewport = options(System::Macos).viewport;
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
