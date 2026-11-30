// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture stage per frame: conversion into a pool slot, the hand-off,
//! the take and the drop. Synthetic pictures from the fake backend.

use std::hint::black_box;
use std::num::NonZeroU8;
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_capture::fake::{FakeCapture, FakePicture, Layout, open_fake};
use garim_core::{CaptureTime, FrameSize};

fn publish(c: &mut Criterion, name: &str, layout: Layout, source: (u32, u32)) {
    let (Ok(source), Ok(output)) = (
        FrameSize::new(source.0, source.1),
        FrameSize::new(1280, 720),
    ) else {
        return;
    };
    let picture = FakePicture::marker(layout, source);
    let capture = FakeCapture::new();
    let Ok((mut camera, mut receivers)) = open_fake(&capture, output, NonZeroU8::MIN) else {
        return;
    };
    let time = CaptureTime::from_duration(Duration::ZERO);
    let mut group = c.benchmark_group("capture");
    group.bench_function(name, |b| {
        b.iter(|| {
            camera.deliver(&picture.picture(), time);
            drop(black_box(receivers[0].next_frame(Duration::ZERO)));
        });
    });
    group.finish();
}

fn benches(c: &mut Criterion) {
    publish(c, "publish_nv12_1280x720", Layout::Nv12, (1280, 720));
    publish(c, "publish_uyvy_1280x720", Layout::Uyvy, (1280, 720));
    publish(c, "publish_yuy2_1280x720", Layout::Yuy2, (1280, 720));
    publish(
        c,
        "publish_nv12_1280x960_cropped",
        Layout::Nv12,
        (1280, 960),
    );
}

criterion_group!(capture, benches);
criterion_main!(capture);
