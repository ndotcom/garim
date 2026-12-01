// SPDX-License-Identifier: GPL-3.0-or-later
//! The Linux transport's conversion per frame: a 1280x720 BGRA picture to
//! YUYV, BT.601 limited range. Synthetic bytes.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_vcam::fake::convert;

const PIXELS: usize = 1280 * 720;

fn benches(c: &mut Criterion) {
    let picture: Vec<u8> = (0..PIXELS * 4).map(|i| (i % 251) as u8).collect();
    let mut yuyv = vec![0_u8; PIXELS * 2];
    let mut group = c.benchmark_group("output");
    group.bench_function("bgra_to_yuyv_1280x720", |b| {
        b.iter(|| black_box(convert(black_box(&picture), &mut yuyv)));
    });
    group.finish();
}

criterion_group!(yuyv_benches, benches);
criterion_main!(yuyv_benches);
