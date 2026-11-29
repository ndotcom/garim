// SPDX-License-Identifier: GPL-3.0-or-later
//! Fakes and checks for tests of covers and of code that calls
//! [`crate::compose`]. Built for this crate's own tests and behind the
//! `test-support` feature for others; a normal build never enables it. It
//! offers no way to make an `OutputFrame`.

use crate::cover::CoverPlan;
use crate::error::StageError;
use crate::frame::{
    CaptureGeneration, Frame, FrameBuffer, FrameMut, GENERATION_TEST_BIT, PixelFormat,
    plane_geometry,
};
use crate::output::{Cover, CoverInput};

/// The byte [`FakeCover::marker`] writes. Not the neutral fill and not a
/// byte the test pictures use, so its presence proves the cover's output was
/// kept.
const MARKER: u8 = 0x5A;
/// The byte [`FakeCover::writes_elsewhere`] writes into its own buffer.
const SCRATCH: u8 = 0xC3;

#[derive(Clone, Copy)]
enum Mode {
    Marker,
    Failing(StageError),
    PartialThenFailing(StageError),
    WritesNothing,
    WritesElsewhere,
}

/// A [`Cover`] with scripted behaviour that counts its calls.
pub struct FakeCover {
    mode: Mode,
    calls: usize,
    scratch: Vec<u8>,
}

impl FakeCover {
    fn with_mode(mode: Mode) -> FakeCover {
        FakeCover {
            mode,
            calls: 0,
            scratch: vec![0; 64],
        }
    }

    /// Writes [`MARKER`] (0x5A) over every byte of every plane, padding
    /// included, and succeeds. Not a copy of the input.
    pub fn marker() -> FakeCover {
        FakeCover::with_mode(Mode::Marker)
    }

    /// Writes nothing and returns `error`.
    pub fn failing(error: StageError) -> FakeCover {
        FakeCover::with_mode(Mode::Failing(error))
    }

    /// Writes the first half of every plane, padding included, with a copy
    /// of the input's bytes at the same offsets where the input has them (the
    /// marker byte elsewhere), then returns `error`.
    pub fn partial_then_failing(error: StageError) -> FakeCover {
        FakeCover::with_mode(Mode::PartialThenFailing(error))
    }

    /// Writes nothing and succeeds.
    pub fn writes_nothing() -> FakeCover {
        FakeCover::with_mode(Mode::WritesNothing)
    }

    /// Writes 0xC3 into its own scratch buffer, nothing into the output, and
    /// succeeds.
    pub fn writes_elsewhere() -> FakeCover {
        FakeCover::with_mode(Mode::WritesElsewhere)
    }

    /// How many times `cover` was called.
    pub fn calls(&self) -> usize {
        self.calls
    }
}

impl Cover for FakeCover {
    fn cover(&mut self, input: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        self.calls += 1;
        match self.mode {
            Mode::Marker => {
                for plane in 0..out.format().plane_count() {
                    if let Some((bytes, _)) = out.plane_mut(plane) {
                        bytes.fill(MARKER);
                    }
                }
                Ok(())
            }
            Mode::Failing(error) => Err(error),
            Mode::PartialThenFailing(error) => {
                let source = input.frame();
                for plane in 0..out.format().plane_count() {
                    let from = source.plane(plane).map_or(&[][..], |(bytes, _)| bytes);
                    if let Some((bytes, _)) = out.plane_mut(plane) {
                        let half = bytes.len() / 2;
                        for (offset, byte) in bytes[..half].iter_mut().enumerate() {
                            *byte = from.get(offset).copied().unwrap_or(MARKER);
                        }
                    }
                }
                Err(error)
            }
            Mode::WritesNothing => Ok(()),
            Mode::WritesElsewhere => {
                self.scratch.fill(SCRATCH);
                Ok(())
            }
        }
    }
}

/// Calls `cover` directly on `out`, without [`crate::compose`]'s checks or
/// neutral pre-fill, so a test sees exactly what the cover writes. Builds no
/// output frame.
pub fn run_cover(
    cover: &mut dyn Cover,
    input: Frame<'_>,
    plan: &CoverPlan,
    out: FrameMut<'_>,
) -> Result<(), StageError> {
    cover.cover(&CoverInput { frame: input, plan }, out)
}

/// Stride padding the sentinel check adds to every row.
const SENTINEL_PADDING: usize = 8;

/// Checks the [`Cover`] contract that every byte of `out`, stride padding
/// included, is written. Runs `cover` twice into its own buffer of
/// `output_format` and the input's size, with strides larger than the row,
/// pre-filled with 0x00 and then 0xFF, so a converting cover is checked in
/// the format it writes.
///
/// # Panics
///
/// When the cover errs, or when a byte holds 0x00 after the first run and
/// 0xFF after the second, naming the first such plane and byte offset.
pub fn assert_cover_writes_every_byte(
    cover: &mut dyn Cover,
    input: Frame<'_>,
    plan: &CoverPlan,
    output_format: PixelFormat,
) {
    let (format, size) = (output_format, input.size());
    let stride = |plane| match plane_geometry(format, size, plane) {
        Ok((row, _)) => row + SENTINEL_PADDING,
        Err(error) => panic!("the output format has no layout for the input size: {error}"),
    };
    let second = (format.plane_count() == 2).then(|| stride(1));
    let mut buffer = match FrameBuffer::with_strides(format, size, stride(0), second) {
        Ok(buffer) => buffer,
        Err(error) => panic!("cannot allocate the sentinel buffer: {error}"),
    };
    let mut runs = Vec::new();
    for sentinel in [0x00, 0xFF] {
        let mut view = buffer.frame_mut();
        for plane in 0..format.plane_count() {
            if let Some((bytes, _)) = view.plane_mut(plane) {
                bytes.fill(sentinel);
            }
        }
        if let Err(error) = run_cover(cover, input, plan, view) {
            panic!("cover failed during the sentinel check: {error}");
        }
        let frame = buffer.frame(input.generation(), input.sequence());
        let planes: Vec<Vec<u8>> = (0..format.plane_count())
            .filter_map(|plane| frame.plane(plane).map(|(bytes, _)| bytes.to_vec()))
            .collect();
        runs.push(planes);
    }
    for (plane, (first, second)) in runs[0].iter().zip(&runs[1]).enumerate() {
        let unwritten = first
            .iter()
            .zip(second)
            .position(|(a, b)| *a == 0x00 && *b == 0xFF);
        if let Some(offset) = unwritten {
            panic!("cover left unwritten plane {plane} byte {offset}");
        }
    }
}

/// A generation with the top bit set, so it never equals one from
/// [`CaptureGeneration::next`].
pub fn fixed_generation(value: u64) -> CaptureGeneration {
    CaptureGeneration(value | GENERATION_TEST_BIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cover::{CoverPlan, CoverRegion};
    use crate::frame::{FrameBuffer, FrameSize};
    use crate::geometry::PixelRect;
    use crate::signal::PolicyOutput;

    /// Runs the check for an NV12 input written as BGRA, as a converting
    /// cover does.
    fn check(mut cover: FakeCover) {
        let buffer = FrameBuffer::new(PixelFormat::Nv12, FrameSize::new(6, 4).unwrap()).unwrap();
        let frame = buffer.frame(fixed_generation(1), 0);
        let mut plan = CoverPlan::new();
        plan.begin(frame.stamp(), PolicyOutput::Covered);
        plan.push(
            CoverRegion::new(
                PixelRect {
                    x: 1,
                    y: 1,
                    width: 2,
                    height: 2,
                },
                None,
            )
            .unwrap(),
        );
        assert_cover_writes_every_byte(&mut cover, frame, &plan, PixelFormat::Bgra8);
    }

    #[test]
    #[should_panic(expected = "left unwritten")]
    fn sentinel_check_fails_a_cover_that_leaves_bytes_unwritten() {
        check(FakeCover::writes_nothing());
    }

    #[test]
    fn sentinel_check_passes_a_cover_that_writes_everything() {
        check(FakeCover::marker());
    }
}
