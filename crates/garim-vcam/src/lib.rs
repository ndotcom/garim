// SPDX-License-Identifier: GPL-3.0-or-later
//! Host side of the virtual camera: IPC to the drivers, wake and sleep.
//!
//! Invariants: the only crate that sees platform differences, behind the
//! `VirtualCamera` and `CameraUsageMonitor` traits; start-up and errors send
//! the neutral frame.

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use garim_core as _;
use thiserror as _;
use tracing as _;
