// SPDX-License-Identifier: GPL-3.0-or-later
//! The macOS tray, and the address opener ([`open`]).
//!
//! The tray is a status item in the menu bar, made with tray-icon:
//!
//! - The glyph is the committed 32 px render at scale 2.0, a 16-point
//!   image (tray-icon 0.27 `src/platform_impl/macos/mod.rs` caps the
//!   height at 22 pt and notes the guidelines' "nearer 16pt"; Qt's
//!   `qcocoasystemtrayicon.mm` keeps 18 pt as the maximum), handed over as
//!   a template image: Apple draws a template from its alpha alone and
//!   recolours it for a light or a dark menu bar, and the glyphs are black
//!   with alpha (`assets/tray/SOURCES.md`).
//! - A click opens the menu, the system's way on macOS (tray-icon's
//!   default `menu_on_left_click`); 가림 열기 is in the menu.
//! - The status item has no accessibility label of its own (tray-icon
//!   offers none): the tooltip is the state sentence and the menu's first
//!   line repeats it as text, as tray-icon, Qt and Electron do there.
//! - No `unsafe`: tray-icon's API is safe, and so are the two calls that
//!   open an address.

use std::sync::{Arc, mpsc};

use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};

use super::tray_menu::{SIDE, actions, decoded, event_for, menu_text};
use super::{Address, NoTray, TrayLabels, log_failure};
use crate::view_model::tray::{Glyph, TrayPresence};
use crate::window::tray::{Shown, TrayEvent, TrayHandle};

/// The icon of `glyph`, decoded from its render: `None` when it does not
/// decode to `SIDE` x `SIDE`.
fn icon(glyph: Glyph) -> Option<Icon> {
    // Two pixels per point: a literal, since `from_rgba_with_scale`
    // asserts that the factor is valid.
    Icon::from_rgba_with_scale(decoded(glyph)?, SIDE, SIDE, 2.0).ok()
}

/// The four icons, decoded once.
struct Icons {
    camera: Icon,
    mask_with_dot: Icon,
    solid_mask: Icon,
    hollow_mask: Icon,
}

impl Icons {
    fn decode() -> Option<Icons> {
        Some(Icons {
            camera: icon(Glyph::Camera)?,
            mask_with_dot: icon(Glyph::MaskWithDot)?,
            solid_mask: icon(Glyph::SolidMask)?,
            hollow_mask: icon(Glyph::HollowMask)?,
        })
    }

    fn of(&self, glyph: Glyph) -> &Icon {
        match glyph {
            Glyph::Camera => &self.camera,
            Glyph::MaskWithDot => &self.mask_with_dot,
            Glyph::SolidMask => &self.solid_mask,
            Glyph::HollowMask => &self.hollow_mask,
        }
    }
}

/// The status item, its state line and its icons.
struct MacTray {
    tray: TrayIcon,
    state: MenuItem,
    icons: Icons,
    events: mpsc::Receiver<TrayEvent>,
}

/// Builds the status item. A failure is logged once, as its kind only.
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
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon_templated(icons.of(Glyph::HollowMask).clone())
        .build()
        .map_err(|_| NoTray::Failed)?;
    Ok(Box::new(MacTray {
        tray,
        state,
        icons,
        events,
    }))
}

/// Sets both handlers, before the status item exists: tray-icon keeps its
/// icon handler in a set-once cell that the first event fixes to "none"
/// when no handler was set (`src/lib.rs`, `TRAY_EVENT_HANDLER`), after
/// which events would pile up in its unread global channel. Icon events
/// (enter, move, leave, a click that opens the menu) mean nothing here and
/// are dropped; menu choices are queued and wake the window.
fn listen(wake: Box<dyn Fn() + Send + Sync>) -> mpsc::Receiver<TrayEvent> {
    let (sender, receiver) = mpsc::channel();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::from(wake);
    TrayIconEvent::set_event_handler(Some(|_: TrayIconEvent| {}));
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if let Some(chosen) = event_for(event.id()) {
            // The receiver goes with the tray; a send after that is moot.
            let _ = sender.send(chosen);
            wake();
        }
    })));
    receiver
}

impl MacTray {
    /// Every icon change goes through here, and through
    /// `set_icon_templated` only: on macOS tray-icon's plain `set_icon`
    /// clears the template flag (0.27 `src/platform_impl/macos/mod.rs`,
    /// `set_icon_inner(icon, false)`), after which the glyph would draw
    /// black on a dark menu bar. The module's tests check that no plain
    /// call is written here. Answers whether the icon was set.
    fn set_glyph(&self, glyph: Glyph) -> bool {
        self.tray
            .set_icon_templated(Some(self.icons.of(glyph).clone()))
            .is_ok()
    }
}

impl TrayHandle for MacTray {
    /// Takes when both the icon and the tooltip were set, as the trait
    /// asks, so a failed update is tried again by the tray state (in
    /// tray-icon 0.27 neither call fails for Garim's icons). The menu's
    /// line is not counted: muda does not report an answer for it.
    fn show(&mut self, shown: &Shown) -> bool {
        let icon = self.set_glyph(shown.glyph);
        let tip = self.tray.set_tooltip(Some(&shown.sentence)).is_ok();
        self.state.set_text(menu_text(&shown.sentence));
        icon && tip
    }

    fn events(&mut self) -> Vec<TrayEvent> {
        self.events.try_iter().collect()
    }

    fn presence(&self) -> TrayPresence {
        TrayPresence::Present
    }

    /// Nothing: the menu bar recolours the template image itself.
    fn refresh(&mut self) {}
}

/// Hands `address` to the handler macOS has for its scheme. Plain
/// `openURL:` on the calling (UI) thread, as Firefox does
/// (`xpcom/io/CocoaFileUtils.mm`); its answer is read only for the
/// warning.
pub(super) fn open(address: Address) {
    let url = NSURL::URLWithString(&NSString::from_str(address.text()));
    let opened = url.is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
    if !opened {
        log_failure(address, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_address_parses_as_a_url() {
        for address in [Address::Homepage, Address::Email, Address::CameraSettings] {
            let parsed = NSURL::URLWithString(&NSString::from_str(address.text()));
            let parsed = parsed.unwrap_or_else(|| panic!("{address:?}"));
            let text = parsed.absoluteString().map(|text| text.to_string());
            assert_eq!(text.as_deref(), Some(address.text()), "{address:?}");
        }
    }

    const GLYPHS: [Glyph; 4] = [
        Glyph::Camera,
        Glyph::MaskWithDot,
        Glyph::SolidMask,
        Glyph::HollowMask,
    ];

    #[test]
    fn every_glyph_has_a_32_px_render_that_decodes() {
        for glyph in GLYPHS {
            assert!(icon(glyph).is_some(), "{glyph:?}");
        }
        assert!(Icons::decode().is_some());
    }

    /// On macOS tray-icon's plain `set_icon` clears the template flag
    /// (0.27 `src/platform_impl/macos/mod.rs`), so the glyph would stop
    /// following the menu bar's colour, and the builder's plain `with_icon`
    /// makes no template; only the templated calls, once each, set the icon
    /// here.
    #[test]
    fn the_icon_is_never_set_without_the_template_flag() {
        let source = include_str!("macos.rs");
        // Spelt in pieces, so this test's own text is not what it finds.
        for prefix in ["set_", "with_"] {
            let plain = [prefix, "icon("].concat();
            let templated = [prefix, "icon_templated("].concat();
            assert!(!source.contains(&plain), "{plain}");
            assert_eq!(source.matches(&templated).count(), 1, "{templated}");
        }
    }

    /// `TrayHandle::show` answers false when the system did not take the
    /// view, so that the tray state tries it again. Outside the tests, no
    /// result of a status item call is assigned to `_` or turned into an
    /// `Option` with `.ok()` and left as a statement.
    #[test]
    fn no_tray_result_is_dropped() {
        let source = include_str!("macos.rs");
        // Spelt in pieces, so this test's own text is not what it finds.
        let test_module = ["#[cfg(test)]", "\nmod tests"].concat();
        let code = source.split(test_module.as_str()).next().unwrap_or(source);
        let code: String = code.split_whitespace().collect();
        let dropped = ["_=", "self.tray"].concat();
        assert!(!code.contains(&dropped), "{dropped}");
        let call = ["self.", "tray."].concat();
        let ignored = [".ok", "();"].concat();
        for statement in code.split(';') {
            let statement = [statement, ";"].concat();
            let ignores = statement.contains(&call) && statement.ends_with(&ignored);
            assert!(!ignores, "{statement}");
        }
    }
}
