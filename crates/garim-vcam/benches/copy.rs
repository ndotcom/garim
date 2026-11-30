// SPDX-License-Identifier: GPL-3.0-or-later
//! The transport's copy per frame: a 1280x720 BGRA picture into driver
//! memory, with and without row padding. Synthetic bytes.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use garim_vcam::fake::copy_rows;

const ROW: usize = 1280 * 4;
const ROWS: usize = 720;

fn copy(c: &mut Criterion, name: &str, stride: usize) {
    let picture: Vec<u8> = (0..ROW * ROWS).map(|i| (i % 251) as u8).collect();
    let mut driver = vec![0_u8; stride * ROWS];
    let mut group = c.benchmark_group("output");
    group.bench_function(name, |b| {
        b.iter(|| black_box(copy_rows(black_box(&picture), ROW, &mut driver, stride)));
    });
    group.finish();
}

fn benches(c: &mut Criterion) {
    copy(c, "copy_rows_1280x720", ROW);
    copy(c, "copy_rows_1280x720_padded", ROW + 64);
}

criterion_group!(copy_benches, benches);
criterion_main!(copy_benches);
