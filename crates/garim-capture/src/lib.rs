// SPDX-License-Identifier: GPL-3.0-or-later
//! Camera capture behind a trait, and pixel-format conversion.
//!
//! A backend implements [`Capture`]. On its capture thread it converts each
//! camera picture once, cropped to fill and centred, into a BGRA slot of a
//! fixed pool, and hands consumers a [`PooledFrame`] through their
//! [`FrameReceiver`]; [`output_for`] turns what a receiver returned into the
//! output frame.
//!
//! Invariants: `cfg(target_os)` and `unsafe` appear only in the per-system
//! backend modules, behind the capture trait (ADR-0013); a capture failure or
//! timeout becomes the neutral frame; no frame is ever written to disk
//! (ADR-0008); after open the frame path allocates nothing.
//!
//! The fake backend is behind the test-only feature `fake`; the crate's own
//! integration tests enable it through a dev-dependency on itself.

mod capture;
mod convert;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod handoff;
mod no_backend;

pub use capture::{Capture, CaptureRequest, Device, DeviceFormat, DeviceId, RateRange};
pub use convert::{ColourRange, Matrix, Plane, SourcePicture, SourcePlanes};
pub use handoff::{FrameReceiver, PooledFrame, output_for};
pub use no_backend::NoBackend;

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use nokhwa as _;
use thiserror as _;
