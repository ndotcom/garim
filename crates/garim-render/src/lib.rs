// SPDX-License-Identifier: GPL-3.0-or-later
//! Face covers (shaded mask, blur) and full-frame substitutes.
//!
//! Invariants: allocation-free per frame; a render error yields the neutral
//! frame, never the raw frame (ADR-0004).

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use garim_core as _;
use thiserror as _;
use tracing as _;
