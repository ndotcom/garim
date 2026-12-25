// SPDX-License-Identifier: GPL-3.0-or-later
//! One criterion group for the preview hand-off: `PreviewTap::offer` at
//! 1280x720, with the reader wanting pictures (a full copy and a swap) and
//! not wanting them (two atomic loads). The copy runs on the output thread
//! inside `send_with`, so it adds to the time the transport's slot is lent.
//!
//! The tap is internal to the pipeline, so its source file is compiled into
//! this benchmark (as the tests share `tests/pipeline/support.rs`). The
//! output frame is made by `compose` from a synthetic frame.

#![expect(
    clippy::unwrap_used,
    reason = "benchmark setup; a failed setup ends the run"
)]

#[path = "../src/pipeline/preview.rs"]
#[expect(
    dead_code,
    reason = "the benchmark drives the tap and reader only, not the window's accessors"
)]
// A check of all targets builds this file with `cfg(test)`, which brings in
// the module's unit tests without their `#[test]` functions.
#[cfg_attr(
    test,
    expect(
        unused_imports,
        reason = "the unit tests' imports, with no test to use them"
    )
)]
mod preview;

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_core::test_support::{fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverRegion, FrameBuffer, FrameMut, FrameSize, OutputFrame,
    OutputLoan, PixelFormat, PixelRect, PolicyConfig, PolicyOutput, StageError, compose,
};

fn size() -> FrameSize {
    FrameSize::new(1280, 720).unwrap()
}

/// Writes a gradient over every byte, alpha opaque.
struct Gradient;

impl Cover for Gradient {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        let (bytes, _) = out.plane_mut();
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = if index % 4 == 3 { 0xFF } else { index as u8 };
        }
        Ok(())
    }
}

/// Calls `body` with a covered 1280x720 output frame.
fn with_frame(body: impl FnOnce(&OutputFrame<'_>)) {
    let input = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let frame = input.frame(
        fixed_generation(1),
        0,
        CaptureTime::from_duration(Duration::ZERO),
    );
    let whole = PixelRect {
        x: 0,
        y: 0,
        width: size().width(),
        height: size().height(),
    };
    let region = CoverRegion::new(whole, None, None).unwrap();
    let plan = fake_plan(frame.stamp(), PolicyOutput::Covered, &[region]);
    let mut out = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let config = PolicyConfig::default();
    let loan = OutputLoan::new(out.frame_mut());
    let output = compose(frame, &plan, &config, &mut Gradient, loan);
    assert_eq!(output.policy(), PolicyOutput::Covered);
    body(&output);
}

fn offer(c: &mut Criterion) {
    let mut group = c.benchmark_group("preview");
    with_frame(|frame| {
        let (mut tap, reader) = preview::pair(size()).unwrap();
        reader.want(true);
        group.bench_function("offer_1280x720_wanted", |b| {
            b.iter(|| tap.offer(black_box(frame), preview::MaskHint::NoBlur, false));
        });
        reader.want(false);
        group.bench_function("offer_1280x720_not_wanted", |b| {
            b.iter(|| tap.offer(black_box(frame), preview::MaskHint::NoBlur, false));
        });
    });
    group.finish();
}

criterion_group!(benches, offer);
criterion_main!(benches);
