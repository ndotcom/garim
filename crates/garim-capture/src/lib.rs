// SPDX-License-Identifier: GPL-3.0-or-later
//! Camera capture behind a trait, and pixel-format conversion.
//!
//! Invariants: `cfg(target_os)` and `unsafe` appear only in the per-system
//! backend modules, behind the capture trait (ADR-0013); a capture failure or
//! timeout becomes the neutral frame; no frame is ever written to disk
//! (ADR-0008).

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use garim_core as _;
use nokhwa as _;
use thiserror as _;
use tracing as _;
