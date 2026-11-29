// SPDX-License-Identifier: GPL-3.0-or-later
//! Face detection, landmarks, tracking and segmentation.
//!
//! Invariants: detects where a face is, never who it is (no embeddings or
//! templates); ONNX Runtime is initialised in one function with telemetry off
//! and `tract` is the CPU fallback (ADR-0007).

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use garim_core as _;
use ort as _;
use thiserror as _;
use tracing as _;
use tract_onnx as _;

pub mod runtime;
