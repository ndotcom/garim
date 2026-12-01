// SPDX-License-Identifier: GPL-3.0-or-later
//! The body of the About screen (가림 정보), reached from Settings and
//! drawn in the same window under a top bar with a back button
//! (`docs/ui-spec.md` section 7.1). Its text comes with a later step; for
//! now the body holds only the bare-face warning.
//!
//! Invariants:
//! - While a bare face is sent or may be held by a reader, the state
//!   table's warning for it is shown under the top bar here too, as on
//!   Settings ([`super::settings_view::warning_strip`]), with no close
//!   button (ADR-0004).
//! - No link here may start a child process on Linux: ADR-0010's rule for
//!   child processes is not met there yet, so on `System::Linux` an
//!   address is plain text and no call opens it. Whoever adds a link keeps
//!   that rule.

use egui::Ui;

use crate::window::settings_view::warning_strip;

/// The screen's title in the top bar.
pub(crate) const TITLE_ID: &str = "about-title";

/// The identifiers of `about.ftl`, for the tests that hold the files and
/// the code to the same list.
#[cfg(test)]
pub(crate) const ABOUT_IDS: &[&str] = &[TITLE_ID];

/// Draws the About body into `ui`: `warning`, when given, as a strip at
/// the top. Never fails.
pub(crate) fn about_view(ui: &mut Ui, warning: Option<&str>) {
    if let Some(text) = warning {
        warning_strip(ui, text);
    }
}
