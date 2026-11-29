// SPDX-License-Identifier: GPL-3.0-or-later
//! Frame pipeline, the cover-policy state machine and the shared frame types.
//!
//! Invariants: depends on no platform or ML crate; time is passed in as a
//! parameter and never read here, so the policy is testable without sleeping;
//! an error on the hot path becomes the neutral frame, never the raw frame (ADR-0004).

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use thiserror as _;
use tracing as _;
