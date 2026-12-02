// SPDX-License-Identifier: GPL-3.0-or-later
//! The stand-in cover the sequences are judged with, and the bytes that tell
//! its output apart.
//!
//! `RegionsOnlyCover` leaves every pixel outside the plan's regions as the
//! camera gave it, as a mask-style cover does, so a region that misses a
//! face shows up as camera pixels inside that face's box. `FakeCover::marker`
//! from `test_support` cannot show this: it writes the whole plane.

use garim_core::{Cover, CoverInput, FaceLostSetting, FrameMut, PolicyOutput, StageError};

/// The camera picture's blue, green and red. Neither neutral nor a cover's
/// byte, so a pixel holding it in all three came from the camera.
pub const CAMERA: u8 = 0x3C;
/// What the stand-in writes inside a region.
pub const MARKER: u8 = 0x5A;
/// What the stand-in writes everywhere under a whole-frame state (strong
/// blur, whole-frame cover): no camera pixel survives it.
pub const STAND_IN: u8 = 0xA5;
/// The neutral fill's blue, green and red.
pub const NEUTRAL: u8 = 0x80;

/// The stand-in cover. Under `NoPerson` and `FaceNotFound(ShowAsIs)` it
/// copies the camera picture; under `Covered` and `Holding` it copies the
/// picture and writes [`MARKER`] inside every region; under the other
/// `FaceNotFound` settings, the freeze included (it sends no pixel of the
/// current camera frame), it writes [`STAND_IN`] everywhere. Alpha is 0xFF
/// throughout.
pub struct RegionsOnlyCover {
    /// A deliberately broken cover leaves out the regions that carry no
    /// track: the remembered regions of faces the tracker has dropped.
    skip_regions_without_a_track: bool,
}

impl RegionsOnlyCover {
    /// The stand-in cover.
    pub fn new() -> RegionsOnlyCover {
        RegionsOnlyCover {
            skip_regions_without_a_track: false,
        }
    }

    /// A broken cover that does not draw regions without a track, to show
    /// that the ledger notices.
    pub fn skipping_regions_without_a_track() -> RegionsOnlyCover {
        RegionsOnlyCover {
            skip_regions_without_a_track: true,
        }
    }
}

fn paint(
    out: &mut FrameMut<'_>,
    rows: std::ops::Range<u32>,
    columns: std::ops::Range<u32>,
    value: u8,
) {
    // One row of the pattern, copied row by row: a per-pixel loop is slow in
    // a debug build.
    let span = (columns.start as usize * 4)..(columns.end as usize * 4);
    let pattern = [value, value, value, 0xFF].repeat(columns.len());
    for y in rows {
        if let Some(row) = out.row_mut(y) {
            row[span.clone()].copy_from_slice(&pattern);
        }
    }
}

impl Cover for RegionsOnlyCover {
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let size = out.size();
        let whole_frame = matches!(
            input.policy(),
            PolicyOutput::FaceNotFound(
                FaceLostSetting::StrongBlur
                    | FaceLostSetting::WholeFrameCover(_)
                    | FaceLostSetting::Freeze
            ) | PolicyOutput::Neutral
        );
        if whole_frame {
            paint(&mut out, 0..size.height(), 0..size.width(), STAND_IN);
            return Ok(());
        }
        for y in 0..size.height() {
            if let (Some(from), Some(to)) = (input.frame().row(y), out.row_mut(y)) {
                to.copy_from_slice(from);
            }
        }
        if !matches!(
            input.policy(),
            PolicyOutput::Covered | PolicyOutput::Holding
        ) {
            return Ok(());
        }
        for region in input.regions() {
            if self.skip_regions_without_a_track && region.track().is_none() {
                continue;
            }
            // Regions arrive clipped to the frame (`CoverPlan::push`).
            let rect = region.rect();
            let (x, y) = (rect.x as u32, rect.y as u32);
            paint(&mut out, y..y + rect.height, x..x + rect.width, MARKER);
        }
        Ok(())
    }
}
