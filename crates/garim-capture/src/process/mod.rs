// SPDX-License-Identifier: GPL-3.0-or-later
//! The neutral half of the capture process (ADR-0032): what the host and
//! the child share on every system, with no platform code and no `unsafe`.
//! The backends supply the memory, the channel and the wake behind seams.

pub(crate) mod child;
#[cfg(any(test, feature = "fake", feature = "helper"))]
pub(crate) mod fake;
mod gate;
pub mod hardening;
pub(crate) mod host;
pub(crate) mod policy;
pub(crate) mod reader;
pub(crate) mod records;
pub(crate) mod ring;
pub(crate) mod seams;
