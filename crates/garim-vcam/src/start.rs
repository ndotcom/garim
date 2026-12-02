// SPDX-License-Identifier: GPL-3.0-or-later
//! How a camera reader starts the host (ADR-0012 item 2): the one argument
//! a host started that way receives, spelled once for every system.

/// The argument a host is started with when a camera reader started it
/// (ADR-0012 item 2). The Windows filter passes exactly this, as the only
/// argument after the quoted path (the generated transport header gives it
/// to the filter as `GARIM_STARTED_BY_CAMERA_ARGUMENT`). The app accepts
/// it: a host started with it takes the one-instance lock and, until a host
/// without a window is built, ends at once with one log line about this
/// start and no window; when another instance runs it ends the same way,
/// and when the lock cannot be tried it logs an error and ends with
/// failure. Whether an installer may register the host for such starts is
/// ADR-0019's list of conditions.
pub const STARTED_BY_CAMERA_ARGUMENT: &str = "--started-by-camera";
