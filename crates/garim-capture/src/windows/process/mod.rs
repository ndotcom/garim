// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's Windows backend (ADR-0032): one unnamed section
//! per start holding the ring and two byte queues, unnamed auto-reset
//! events for the wake, the child started with inheritance off inside a
//! kill-on-close job, and its side, which takes its handles from the
//! process its token names and checks their kinds before it maps or waits
//! on anything. The in-process backend (`MediaFoundation`) is what the
//! child opens; nothing here is on the product's path until the switch.
//!
//! Every `unsafe` of this backend is in `sys`.

mod backend;
mod channel;
mod enter;
mod memory;
mod policy;
mod queue;
/// Roles of the test helper binary; not an API.
#[cfg(feature = "helper")]
pub mod roles;
mod spawn;
mod sys;
#[cfg(test)]
mod tests;
