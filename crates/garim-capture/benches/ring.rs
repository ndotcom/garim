// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's ring per frame (ADR-0032): the child's publish
//! and the host's take (peek, copy into a pool slot, hand-off), at the
//! output size. Synthetic frames. No budget is written for these yet: one
//! is set once both reference machines have been measured.

use std::hint::black_box;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_capture::fake::ProcessRing;
use garim_core::{CaptureGeneration, CaptureTime, FrameBuffer, FrameSize, PixelFormat};

fn benches(c: &mut Criterion) {
    let Ok(size) = FrameSize::new(1280, 720) else {
        return;
    };
    let Some((mut ring, mut receiver)) = ProcessRing::new(size) else {
        return;
    };
    let Ok(picture) = FrameBuffer::new(PixelFormat::Bgra8, size) else {
        return;
    };
    let mut nanos = 0;
    let mut group = c.benchmark_group("capture");
    group.bench_function("ring_publish_1280x720", |b| {
        b.iter(|| {
            nanos += 1;
            let time = CaptureTime::from_duration(Duration::from_nanos(nanos));
            let frame = picture.frame(CaptureGeneration::next(), 0, time);
            black_box(ring.publish(&frame));
        });
    });
    group.bench_function("ring_take_1280x720", |b| {
        b.iter(|| {
            nanos += 1;
            let time = CaptureTime::from_duration(Duration::from_nanos(nanos));
            let frame = picture.frame(CaptureGeneration::next(), 0, time);
            ring.publish(&frame);
            black_box(ring.take(time));
            drop(black_box(receiver.next_frame(Duration::ZERO)));
        });
    });
    group.finish();
}

criterion_group!(capture, benches);
criterion_main!(capture);
