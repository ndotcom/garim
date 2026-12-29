// SPDX-License-Identifier: GPL-3.0-or-later
//! What the macOS and the Windows trays share, written once so that the
//! menu's ids, items and order cannot differ between systems
//! (`docs/ui-spec.md` section 5: one native menu on all platforms): the
//! menu's items and their events, the glyphs' renders, how a sentence
//! becomes the tooltip and the menu's first line, the icon click that
//! opens the window, and the pure rules of the Windows glyph's colour.
//!
//! Nothing here calls into the system; every function is tested on any
//! system that builds a tray.

use tray_icon::menu::{MenuId, MenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

use super::TrayLabels;
use crate::view_model::tray::Glyph;
use crate::window::tray::TrayEvent;

const OPEN_ID: &str = "garim-tray-open";
const SETTINGS_ID: &str = "garim-tray-settings";
const HELP_ID: &str = "garim-tray-help";
const QUIT_ID: &str = "garim-tray-quit";

/// The side of the renders used, in pixels.
pub(super) const SIDE: u32 = 32;

/// The most UTF-16 units of a tooltip: Windows' `szTip` holds 128 with
/// its terminating NUL, and tray-icon 0.27 copies at most 128 units into
/// it without making room for the NUL (`src/platform_impl/windows/
/// mod.rs`, `set_tooltip`), so 127 leaves the NUL in place.
const TOOLTIP_UNITS: usize = 127;

/// The 32 px render of each glyph (`assets/tray/<glyph>-32.png`): black
/// with alpha (`assets/tray/SOURCES.md`).
pub(super) fn render(glyph: Glyph) -> &'static [u8] {
    match glyph {
        Glyph::Camera => include_bytes!("../../../../assets/tray/camera-32.png"),
        Glyph::MaskWithDot => include_bytes!("../../../../assets/tray/mask-dot-32.png"),
        Glyph::SolidMask => include_bytes!("../../../../assets/tray/mask-solid-32.png"),
        Glyph::HollowMask => include_bytes!("../../../../assets/tray/mask-hollow-32.png"),
    }
}

/// The RGBA pixels of `glyph`'s render: `None` when it does not decode to
/// `SIDE` x `SIDE`.
pub(super) fn decoded(glyph: Glyph) -> Option<Vec<u8>> {
    let decoded = eframe::icon_data::from_png_bytes(render(glyph)).ok()?;
    (decoded.width == SIDE && decoded.height == SIDE).then_some(decoded.rgba)
}

/// The event a menu item stands for; `None` for the state line, which is
/// disabled, and for any other id.
pub(super) fn event_for(id: &MenuId) -> Option<TrayEvent> {
    if id == OPEN_ID {
        Some(TrayEvent::Open)
    } else if id == SETTINGS_ID {
        Some(TrayEvent::Settings)
    } else if id == HELP_ID {
        Some(TrayEvent::Help)
    } else if id == QUIT_ID {
        Some(TrayEvent::Quit)
    } else {
        None
    }
}

/// The menu's items under the state line and its separator, in
/// `docs/ui-spec.md` section 5's order, leaving out the items not built
/// yet: 가림 열기, 설정, 도움말, 가림 종료. Making them needs no main
/// thread; only adding them to a menu does (muda 0.22 creates the native
/// item then).
pub(super) fn actions(labels: &TrayLabels) -> [MenuItem; 4] {
    [
        (OPEN_ID, &labels.open),
        (SETTINGS_ID, &labels.settings),
        (HELP_ID, &labels.help),
        (QUIT_ID, &labels.quit),
    ]
    .map(|(id, text)| MenuItem::with_id(id, menu_text(text), true, None))
}

/// `text` as muda shows it, with each `&` doubled to be drawn as itself.
/// On macOS muda drops a lone `&` as a mnemonic (muda 0.22
/// `src/platform_impl/macos/util.rs`, `strip_mnemonic`); on Windows muda
/// hands the text to a Win32 menu, where `&` marks a mnemonic and `&&`
/// draws one.
pub(super) fn menu_text(text: &str) -> String {
    text.replace('&', "&&")
}

/// The window opens on a left click, when the button is released, as
/// Windows' own tray icons act; anything else (the right click, which
/// opens the menu, a press, a double click, the pointer moving) is `None`.
#[cfg_attr(
    all(target_os = "macos", not(test)),
    expect(dead_code, reason = "the macOS status item opens its menu on a click")
)]
pub(super) fn click_event(event: &TrayIconEvent) -> Option<TrayEvent> {
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => Some(TrayEvent::Open),
        _ => None,
    }
}

/// The tooltip and the menu's first line for `sentence`: the tooltip is
/// cut to `TOOLTIP_UNITS` UTF-16 units on a character boundary; the menu
/// line is whole, with each `&` doubled ([`menu_text`]).
#[cfg_attr(
    all(target_os = "macos", not(test)),
    expect(dead_code, reason = "macOS has no tooltip limit to cut to")
)]
pub(super) fn tray_texts(sentence: &str) -> (&str, String) {
    let mut units = 0;
    let mut end = sentence.len();
    for (index, character) in sentence.char_indices() {
        units += character.len_utf16();
        if units > TOOLTIP_UNITS {
            end = index;
            break;
        }
    }
    (&sentence[..end], menu_text(sentence))
}

/// The Windows taskbar's colour, which the glyph's colour follows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(
    all(target_os = "macos", not(test)),
    expect(dead_code, reason = "macOS recolours a template image itself")
)]
pub(super) enum Theme {
    /// A dark taskbar: the glyph is drawn white.
    DarkTaskbar,
    /// A light taskbar: the glyph is drawn black, as rendered.
    LightTaskbar,
}

/// The theme for a reading of `SystemUsesLightTheme`: `DarkTaskbar` only
/// when the value reads 0.
///
/// Telegram, PowerToys and qBittorrent read this same value, and 0 means
/// a dark taskbar. A value that is missing or cannot be read is Garim's
/// own call: 0 is the one reading that says "dark taskbar", so only it
/// draws the white glyph. The stated limit: a Windows without the value
/// and with a dark taskbar shows a black glyph.
#[cfg_attr(
    all(target_os = "macos", not(test)),
    expect(dead_code, reason = "macOS recolours a template image itself")
)]
pub(super) fn theme_of(read: Option<u32>) -> Theme {
    if read == Some(0) {
        Theme::DarkTaskbar
    } else {
        Theme::LightTaskbar
    }
}

/// The theme to record after a refresh read `read`: `read` when it
/// differs from `recorded` and its icon was taken (`set_ok`), else
/// `recorded`, so an icon the system refused is set again at the next
/// refresh.
#[cfg_attr(
    all(target_os = "macos", not(test)),
    expect(dead_code, reason = "macOS recolours a template image itself")
)]
pub(super) fn next_theme(recorded: Theme, read: Theme, set_ok: bool) -> Theme {
    if read != recorded && set_ok {
        read
    } else {
        recorded
    }
}

/// `rgba` with every pixel's colour set to white and its alpha kept: the
/// glyph for a dark taskbar.
#[cfg_attr(
    all(target_os = "macos", not(test)),
    expect(dead_code, reason = "macOS recolours a template image itself")
)]
pub(super) fn tinted_white(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[.., alpha]| [u8::MAX, u8::MAX, u8::MAX, alpha])
        .collect()
}

#[cfg(test)]
mod tests {
    use tray_icon::dpi::PhysicalPosition;
    use tray_icon::{Icon, Rect, TrayIconId};

    use super::*;

    const GLYPHS: [Glyph; 4] = [
        Glyph::Camera,
        Glyph::MaskWithDot,
        Glyph::SolidMask,
        Glyph::HollowMask,
    ];

    #[test]
    fn each_glyph_has_its_own_render() {
        for (index, glyph) in GLYPHS.iter().enumerate() {
            for other in &GLYPHS[index + 1..] {
                assert_ne!(render(*glyph), render(*other), "{glyph:?} {other:?}");
            }
        }
    }

    #[test]
    fn every_glyph_has_a_black_and_a_white_icon() {
        for glyph in GLYPHS {
            let black = decoded(glyph).unwrap_or_else(|| panic!("{glyph:?}"));
            assert_eq!(black.len(), (SIDE * SIDE * 4) as usize, "{glyph:?}");
            let white = tinted_white(&black);
            assert!(
                black
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|&[.., alpha]| alpha > 0),
                "{glyph:?}"
            );
            for rgba in [black, white] {
                assert!(Icon::from_rgba(rgba, SIDE, SIDE).is_ok(), "{glyph:?}");
            }
        }
    }

    #[test]
    fn the_white_tint_keeps_alpha_and_sets_colour() {
        let rgba = [0, 0, 0, 255, 10, 20, 30, 0, 0, 0, 0, 128];
        let tinted = tinted_white(&rgba);
        assert_eq!(
            tinted,
            [255, 255, 255, 255, 255, 255, 255, 0, 255, 255, 255, 128]
        );
        assert!(tinted_white(&[]).is_empty());
    }

    #[test]
    fn only_a_value_of_zero_reads_as_a_dark_taskbar() {
        assert_eq!(theme_of(Some(0)), Theme::DarkTaskbar);
        for read in [Some(1), Some(2), None] {
            assert_eq!(theme_of(read), Theme::LightTaskbar, "{read:?}");
        }
    }

    #[test]
    fn a_failed_theme_reset_is_retried() {
        use Theme::{DarkTaskbar as Dark, LightTaskbar as Light};
        // (recorded, read, set_ok) -> recorded after the refresh.
        for (recorded, read, set_ok, expected) in [
            (Light, Dark, true, Dark),
            (Light, Dark, false, Light),
            (Dark, Light, true, Light),
            (Dark, Light, false, Dark),
            (Dark, Dark, true, Dark),
            (Dark, Dark, false, Dark),
            (Light, Light, true, Light),
            (Light, Light, false, Light),
        ] {
            let next = next_theme(recorded, read, set_ok);
            assert_eq!(next, expected, "{recorded:?} {read:?} {set_ok}");
        }
    }

    /// A sentence of `units` UTF-16 units, all ASCII.
    fn ascii(units: usize) -> String {
        "a".repeat(units)
    }

    #[test]
    fn the_tooltip_is_cut_and_the_menu_line_is_whole() {
        for (units, kept) in [(126, 126), (127, 127), (128, 127), (129, 127)] {
            let sentence = ascii(units);
            let (tooltip, line) = tray_texts(&sentence);
            assert_eq!(tooltip.encode_utf16().count(), kept, "{units}");
            assert!(sentence.starts_with(tooltip), "{units}");
            assert_eq!(line, sentence, "{units}");
        }
        // A surrogate pair whose second unit would be the 128th: dropped whole.
        let straddling = format!("{}😀b", ascii(126));
        let (tooltip, _) = tray_texts(&straddling);
        assert_eq!(tooltip, ascii(126));
        // A pair that ends on the 127th unit is kept.
        let fitting = format!("{}😀b", ascii(125));
        assert_eq!(tray_texts(&fitting).0, format!("{}😀", ascii(125)));
        assert_eq!(tray_texts(""), ("", String::new()));
        let long = format!("{}&{}", ascii(100), ascii(99));
        let (tooltip, line) = tray_texts(&long);
        assert_eq!(tooltip.encode_utf16().count(), 127);
        assert_eq!(line, format!("{}&&{}", ascii(100), ascii(99)));
    }

    /// The not-released sentence is the tray's whole tooltip while the
    /// camera's end is overdue; Windows cuts a tooltip at this length, so
    /// in every shipped language it must fit uncut.
    #[test]
    fn the_not_released_sentence_fits_the_tooltip_in_every_language() {
        use crate::i18n::{Locale, Strings};
        for locale in Locale::SHIPPED {
            let sentence = Strings::new(locale).label("state-strip-camera-not-released");
            let units = sentence.encode_utf16().count();
            assert!(units <= TOOLTIP_UNITS, "{locale:?}: {units} units");
        }
    }

    #[test]
    fn a_left_release_opens_and_nothing_else_does() {
        let id = TrayIconId::new("garim");
        let position = PhysicalPosition::new(1.0, 2.0);
        let rect = Rect::default();
        let click = |button, button_state| TrayIconEvent::Click {
            id: id.clone(),
            position,
            rect,
            button,
            button_state,
        };
        let up = MouseButtonState::Up;
        let down = MouseButtonState::Down;
        assert_eq!(
            click_event(&click(MouseButton::Left, up)),
            Some(TrayEvent::Open)
        );
        let others = [
            click(MouseButton::Left, down),
            click(MouseButton::Right, up),
            click(MouseButton::Right, down),
            click(MouseButton::Middle, up),
            TrayIconEvent::DoubleClick {
                id: id.clone(),
                position,
                rect,
                button: MouseButton::Left,
            },
            TrayIconEvent::Enter {
                id: id.clone(),
                position,
                rect,
            },
            TrayIconEvent::Move {
                id: id.clone(),
                position,
                rect,
            },
            TrayIconEvent::Leave {
                id: id.clone(),
                position,
                rect,
            },
        ];
        for event in &others {
            assert_eq!(click_event(event), None, "{event:?}");
        }
    }

    #[test]
    fn the_menu_ids_map_to_their_events() {
        assert_eq!(event_for(&MenuId::new(OPEN_ID)), Some(TrayEvent::Open));
        assert_eq!(
            event_for(&MenuId::new(SETTINGS_ID)),
            Some(TrayEvent::Settings)
        );
        assert_eq!(event_for(&MenuId::new(HELP_ID)), Some(TrayEvent::Help));
        assert_eq!(event_for(&MenuId::new(QUIT_ID)), Some(TrayEvent::Quit));
        assert_eq!(event_for(&MenuId::new("1")), None);
    }

    #[test]
    fn the_menu_lists_open_settings_help_quit() {
        let labels = TrayLabels {
            open: "open".to_owned(),
            settings: "settings".to_owned(),
            help: "help".to_owned(),
            quit: "quit".to_owned(),
        };
        let items =
            actions(&labels).map(|item| (item.id().clone(), item.text(), item.is_enabled()));
        let expected = [
            (MenuId::new(OPEN_ID), "open".to_owned(), true),
            (MenuId::new(SETTINGS_ID), "settings".to_owned(), true),
            (MenuId::new(HELP_ID), "help".to_owned(), true),
            (MenuId::new(QUIT_ID), "quit".to_owned(), true),
        ];
        assert_eq!(items, expected);
    }

    #[test]
    fn an_ampersand_in_a_menu_line_is_drawn_as_itself() {
        assert_eq!(menu_text("AT&T"), "AT&&T");
    }
}
