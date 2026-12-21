// SPDX-License-Identifier: GPL-3.0-or-later
//! The one frame [`crate::FrameCover`] keeps: for the freeze
//! (`FaceLostSetting::Freeze`) and for the standing picture of the
//! health-mask style (ADR-0004, amendment of 2026-12-05). One buffer serves
//! both: a later live frame with a held region replaces an earlier
//! all-detected one, and a freeze after it then sends the solid cover (the
//! plan's cost 8; two buffers would cost 7.4 MB at 720p for a rarely used
//! combination).
//!
//! Output pixels only, never the camera's alone; memory only, never logged
//! or written anywhere but the output; dropped in another capture
//! generation.

use garim_core::{CaptureGeneration, CaptureTime, FREEZE_BOUND, FrameMut};

/// What the kept frame was drawn from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct KeptFrom {
    pub(crate) generation: CaptureGeneration,
    pub(crate) time: CaptureTime,
    /// Drawn `Covered` with every region a face detected in that frame,
    /// from a plan that allows the freeze (no record that does not count
    /// alive, ADR-0004's second amendment of 2026-12-20): only such a frame
    /// may be frozen.
    pub(crate) all_detected: bool,
    /// Drawn with a region left as the frame is (ADR-0004's amendment of
    /// 2026-12-21), so a face may show in it without its mask: a stand on
    /// it says so, and it is never `all_detected`.
    pub(crate) undrawn: bool,
}

pub(crate) struct Kept {
    /// Tightly packed BGRA rows of the cover's size, alpha 0xFF.
    pub(crate) pixels: Box<[u8]>,
    /// `None` while nothing is kept.
    pub(crate) from: Option<KeptFrom>,
    /// The cover was built with the hold's switch, so this frame may stand;
    /// cleared when the switch is turned off, and never set again in place.
    pub(crate) for_standing: bool,
}

impl Kept {
    /// A zeroed buffer of `len` bytes, nothing kept.
    pub(crate) fn new(len: usize, for_standing: bool) -> Kept {
        Kept {
            pixels: vec![0; len].into_boxed_slice(),
            from: None,
            for_standing,
        }
    }

    /// The pixels the freeze may send at `time`: an all-detected frame of
    /// `generation`, at most [`FREEZE_BOUND`] older, `time` not before it.
    pub(crate) fn for_freeze(
        &self,
        generation: CaptureGeneration,
        time: CaptureTime,
    ) -> Option<&[u8]> {
        let from = self.from.filter(|from| from.all_detected)?;
        let age = time.checked_duration_since(from.time)?;
        (from.generation == generation && age <= FREEZE_BOUND).then_some(&self.pixels[..])
    }

    /// The pixels a stand request may send at `time`: a frame of
    /// `generation` captured at or after `not_before` and at most
    /// [`FREEZE_BOUND`] (the 60 s of `Cover`'s contract) before `time`; a
    /// frame captured after `time` has no known age and does not stand.
    /// With the pixels, whether that frame had a region left undrawn.
    pub(crate) fn for_stand(
        &self,
        generation: CaptureGeneration,
        time: CaptureTime,
        not_before: CaptureTime,
    ) -> Option<(&[u8], bool)> {
        let from = self.from.filter(|from| from.time >= not_before)?;
        let age = time.checked_duration_since(from.time)?;
        let fits = from.generation == generation && age <= FREEZE_BOUND;
        fits.then_some((&self.pixels[..], from.undrawn))
    }

    /// Copies `out`'s `rows` rows of `row_bytes` into the buffer and records
    /// `from`; a row that cannot be read leaves nothing kept.
    pub(crate) fn write(&mut self, out: &mut FrameMut<'_>, row_bytes: usize, from: KeptFrom) {
        let rows = (0..out.size().height()).zip(self.pixels.chunks_exact_mut(row_bytes));
        for (y, to) in rows {
            match out.row_mut(y) {
                Some(row) if row.len() == to.len() => to.copy_from_slice(row),
                _ => {
                    self.from = None;
                    return;
                }
            }
        }
        self.from = Some(from);
    }
}
