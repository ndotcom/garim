// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the Settings screen, which replaces the main view in the
//! same window under a top bar with a back button (`docs/ui-spec.md`
//! section 7). Its rows come with later steps; for now the body holds only
//! the bare-face warning.
//!
//! Invariants:
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it is shown under the top bar on this screen too,
//!   in the main view's strip look, with no close button (ui-spec 6;
//!   ADR-0004): the main view, which says it there, is not on screen.
//! - Nothing here reads the keeper or a picture: the caller passes the
//!   formatted sentence.

use egui::{CornerRadius, Margin, Ui};

use crate::theme::fonts;
use crate::theme::tokens::{self, radius, space};

/// The screen's title in the top bar.
pub(crate) const TITLE_ID: &str = "settings-title";

/// The identifiers of `settings.ftl`, for the tests that hold the files
/// and the code to the same list.
#[cfg(test)]
pub(crate) const SETTINGS_IDS: &[&str] = &[TITLE_ID];

/// Draws the Settings body into `ui`: `warning`, when given, as a strip at
/// the top. Never fails.
pub(crate) fn settings_view(ui: &mut Ui, warning: Option<&str>) {
    if let Some(text) = warning {
        warning_strip(ui, text);
    }
}

/// `text` in the look of the main view's strip (`bg-layer-floating`,
/// `t4-regular` in `fg-neutral`, 12 by 16 of padding, wrapped and never
/// cut), 16 in from each side; a label node, with no close button.
pub(crate) fn warning_strip(ui: &mut Ui, text: &str) {
    let palette = tokens::palette(ui.ctx().theme());
    let side = space::X4 as i8;
    egui::Frame::NONE
        .fill(palette.bg_layer_floating.color32())
        .corner_radius(CornerRadius::same(radius::R3 as u8))
        .outer_margin(Margin::symmetric(side, 0))
        .inner_margin(Margin::symmetric(side, space::X3 as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let rich = fonts::rich(text, &tokens::T4_REGULAR).color(palette.fg_neutral.color32());
            ui.add(egui::Label::new(rich).wrap());
        });
}
