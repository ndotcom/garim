// SPDX-License-Identifier: GPL-3.0-or-later
//! The main window: its frame and top bar (`chrome`, ADR-0020), the
//! eframe app that opens it (`app`, through [`run`]), its preview block
//! and the per-pass logic that feeds it, testable without an event loop:
//! [`picture`] turns a preview picture into an egui texture, [`pass`]
//! decides on every pass what may be shown, and [`main_view`] draws it.
//! Settings, its four information screens, the licence's full text and
//! Help replace the main view in the same window (`settings_view`,
//! `info_view`, `licences_view`, `licence_text`, `help_view`), and
//! while first run has a required step, the setup view replaces the
//! preview and the controls under the main screen's bar (`setup_view`).
//!
//! Invariants:
//! - The picture on screen is built only from a
//!   [`crate::pipeline::PreviewImage`], itself copied only from an output
//!   frame. It is never stored, logged, put into the accessibility tree or
//!   into a test snapshot.
//! - The state shown is the state of the very picture drawn on that pass:
//!   [`crate::view_model::Facts::picture`] is
//!   [`picture::PreviewTexture::policy`] of the texture drawn, or `None` when
//!   none is drawn.
//! - No stale picture: when the loop is not live, when the loop changed, and
//!   after a gap between passes (a minimise, a lapsed lease, a wake from
//!   sleep), the picture is cleared before anything is drawn.
//! - The picture is shown as sent, not mirrored (maintainer, 2026-12-02).

pub(crate) mod app;
pub mod bare;
pub(crate) mod chrome;
pub(crate) mod controls;
pub(crate) mod group;
pub(crate) mod help_view;
pub(crate) mod icons;
pub(crate) mod info_view;
pub(crate) mod licence_text;
pub(crate) mod licences_view;
pub mod main_view;
pub mod pass;
pub(crate) mod picker_view;
pub mod picture;
pub(crate) mod picture_grid;
pub(crate) mod select;
pub(crate) mod settings_view;
pub(crate) mod setup_view;
#[cfg(test)]
pub(crate) mod test_support;
pub(crate) mod tray;

pub use app::{
    CameraAccess, DriverSetupSeam, Failed, Parts, RestartSeam, StartScreen, UpdateSeam, run,
};
