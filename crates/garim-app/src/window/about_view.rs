// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the About screen (가림 정보), reached from Settings and
//! drawn in the same window under a top bar with a back button
//! (`docs/ui-spec.md` section 7.1).
//!
//! Invariants:
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it is shown under the top bar here too, as on
//!   Settings ([`super::settings_view::warning_strip`]), with no close
//!   button (ADR-0004).
//! - The homepage and the e-mail address are shown as text only; opening
//!   them is issue #220 (<https://github.com/ndotcom/garim/issues/220>).
//!   No text here is selectable: with eframe's clipboard off, a copy
//!   would reach only egui's own clipboard, never another program.
//! - No link may start a child process on Linux: ADR-0010's rule for
//!   child processes is not met there yet. Whoever adds a link keeps that
//!   rule.

use egui::{Align, Layout, Margin, Ui, vec2};

use crate::i18n::Strings;
use crate::theme::fonts;
use crate::theme::tokens::{self, TextToken, size, space};
use crate::window::settings_view::warning_strip;

/// The screen's title in the top bar.
pub(crate) const TITLE_ID: &str = "about-title";

/// The identifiers of `about.ftl`, for the tests that hold the files and
/// the code to the same list.
#[cfg(test)]
pub(crate) const ABOUT_IDS: &[&str] = &[
    TITLE_ID,
    STORY_ID,
    STORY_IDS[0],
    STORY_IDS[1],
    STORY_IDS[2],
    AUTHOR_ID,
    AUTHOR_NAME_ID,
    AUTHOR_LINE_ID,
    HOMEPAGE_ID,
    EMAIL_ID,
    VERSION_ID,
];

const STORY_ID: &str = "about-story";
const STORY_IDS: [&str; 3] = ["about-story-1", "about-story-2", "about-story-3"];
const AUTHOR_ID: &str = "about-author";
const AUTHOR_NAME_ID: &str = "about-author-name";
const AUTHOR_LINE_ID: &str = "about-author-line";
const HOMEPAGE_ID: &str = "about-homepage";
const EMAIL_ID: &str = "about-email";
const VERSION_ID: &str = "about-version";

/// The homepage and the e-mail address, shown as text only.
pub(crate) const HOMEPAGE: &str = "netwalk.me";
pub(crate) const EMAIL: &str = "sh@netwalk.me";

/// This build's own version.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Draws the About body into `ui`: `warning`, when given, as a strip at
/// the top that stays put, then the scrolling text. Nothing here asks for
/// an address to be opened. Never fails.
pub(crate) fn about_view(ui: &mut Ui, strings: &Strings, warning: Option<&str>) {
    if let Some(text) = warning {
        warning_strip(ui, text);
    }
    egui::ScrollArea::vertical()
        .id_salt("garim-about")
        .auto_shrink([false; 2])
        .show(ui, |ui| body(ui, strings));
}

/// Top to bottom: 가림을 만든 이야기 and its three paragraphs, 만든이 with
/// the name and its sentence, 홈페이지, 이메일, 버전.
fn body(ui: &mut Ui, strings: &Strings) {
    // The rows carry their own padding, as the CSS's do.
    ui.spacing_mut().item_spacing.y = 0.0;
    header(ui, &strings.label(STORY_ID));
    for id in STORY_IDS {
        padded(ui, ROW, |ui| {
            text(ui, &strings.label(id), &tokens::T5_REGULAR, false)
        });
    }
    header(ui, &strings.label(AUTHOR_ID));
    padded(ui, ROW, |ui| {
        text(
            ui,
            &strings.label(AUTHOR_NAME_ID),
            &tokens::T5_REGULAR,
            false,
        );
        ui.add_space(DETAIL_GAP);
        text(
            ui,
            &strings.label(AUTHOR_LINE_ID),
            &tokens::T3_REGULAR,
            true,
        );
    });
    row(ui, &strings.label(HOMEPAGE_ID), |ui| plain(ui, HOMEPAGE));
    row(ui, &strings.label(EMAIL_ID), |ui| plain(ui, EMAIL));
    row(ui, &strings.label(VERSION_ID), |ui| plain(ui, VERSION));
}

/// `.row`'s padding: 12 above and below, 16 at the sides.
const ROW: Margin = Margin::symmetric(space::X4 as i8, space::X3 as i8);
/// `.list-header`'s padding: 16 above and at the sides, 8 below.
const HEADER: Margin = Margin {
    left: space::X4 as i8,
    right: space::X4 as i8,
    top: space::X4 as i8,
    bottom: space::X2 as i8,
};
/// `.body`'s gap between a row's name and its line.
const DETAIL_GAP: f32 = 2.0;

/// `add` inside `margin`, as wide as the list.
fn padded(ui: &mut Ui, margin: Margin, add: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// `.list-header`, as Settings' group names.
fn header(ui: &mut Ui, label: &str) {
    padded(ui, HEADER, |ui| text(ui, label, &tokens::T4_BOLD, false));
}

/// `label` in `token`'s style, wrapped to the list's width, in
/// `fg-neutral`, or `fg-neutral-muted` when `muted`; not selectable.
fn text(ui: &mut Ui, label: &str, token: &TextToken, muted: bool) {
    let palette = tokens::palette(ui.ctx().theme());
    let colour = if muted {
        palette.fg_neutral_muted
    } else {
        palette.fg_neutral
    };
    let rich = fonts::rich(label, token).color(colour.color32());
    ui.add(egui::Label::new(rich).wrap().selectable(false));
}

/// One `.row` at least 46 tall: `name` on the left, `suffix` at its end.
fn row(ui: &mut Ui, name: &str, suffix: impl FnOnce(&mut Ui)) {
    padded(ui, ROW, |ui| {
        let height = size::ROW_MIN - 2.0 * space::X3;
        let layout = Layout::left_to_right(Align::Center);
        ui.allocate_ui_with_layout(vec2(ui.available_width(), height), layout, |ui| {
            ui.set_min_height(height);
            text(ui, name, &tokens::T5_REGULAR, false);
            ui.with_layout(Layout::right_to_left(Align::Center), suffix);
        });
    });
}

/// `.suffix`: `t4-regular`, muted, never a link.
fn plain(ui: &mut Ui, value: &str) {
    text(ui, value, &tokens::T4_REGULAR, true);
}
