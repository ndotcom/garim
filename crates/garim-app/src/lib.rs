// SPDX-License-Identifier: GPL-3.0-or-later
//! The parts of Garim's tray app that run without a window: the frame loop,
//! generic over the camera, detector, cover and virtual camera so tests
//! drive it with fakes, and the view model's pure logic.

pub mod pipeline;
pub mod view_model;
