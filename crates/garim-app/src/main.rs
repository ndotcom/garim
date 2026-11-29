// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's tray app and window, and its settings.
//!
//! Invariants: the updater is the only networked module, off until the user
//! enables it; no telemetry; user-visible text comes from `fluent`.

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use eframe as _;
use egui as _;
use fluent_bundle as _;
use garim_capture as _;
use garim_core as _;
use garim_render as _;
use garim_vcam as _;
use garim_vision as _;
use tracing as _;
use tracing_subscriber as _;
use tray_icon as _;

fn main() -> anyhow::Result<()> {
    Ok(())
}
