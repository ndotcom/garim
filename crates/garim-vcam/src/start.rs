// SPDX-License-Identifier: GPL-3.0-or-later
//! How a camera reader starts the host (ADR-0012 item 2): the one argument
//! a host started that way receives, spelled once for every system.

/// The argument a host is started with when a camera reader started it
/// (ADR-0012 item 2). The Windows filter passes exactly this, as the only
/// argument after the quoted path (the generated transport header gives it
/// to the filter as `GARIM_STARTED_BY_CAMERA_ARGUMENT`). The app's side,
/// accepting it and ending silently when another instance runs, is not
/// built yet; until it is, a host started with it exits with a usage error
/// (ADR-0021, "the filter starts the host", Limits).
pub const STARTED_BY_CAMERA_ARGUMENT: &str = "--started-by-camera";
