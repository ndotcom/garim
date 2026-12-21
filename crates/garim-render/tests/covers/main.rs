// SPDX-License-Identifier: GPL-3.0-or-later
//! `FrameCover` through its public API and `garim_core::test_support`, on
//! synthetic frames only (`tests/fixtures/SOURCES.md`).

#![expect(
    clippy::unwrap_used,
    reason = "test setup and assertions; a failed setup fails the test"
)]

mod artwork;
mod background;
mod black_cover;
mod common;
mod failure_modes;
mod fills;
mod freeze;
mod goldens;
mod hold;
mod mask_drawn;
mod mask_hold;
mod mosaic;
mod own;
mod region_blur;
mod stand;
mod strong_blur;
mod undrawn;
mod whole_frame;
