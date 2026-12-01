// SPDX-License-Identifier: GPL-3.0-or-later
//! The transport's copy per frame: a 1280x720 BGRA picture into driver
//! memory, with and without row padding, and on Windows one send of a
//! neutral frame into a real slot of the transport's section. Synthetic
//! bytes.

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

/// One `send_with` of a neutral frame into a running Windows transport,
/// under a tag of its own so a host may run beside it.
#[cfg(windows)]
fn slot_write(c: &mut Criterion) {
    use garim_core::{FrameSize, OutputFrame};
    use garim_vcam::{SectionCamera, VirtualCamera};

    let Ok(size) = FrameSize::new(1280, 720) else {
        return;
    };
    let tag = format!("bench{}", std::process::id());
    let Ok(mut camera) = SectionCamera::with_tag(size, &tag) else {
        return;
    };
    if camera.start().is_err() {
        return;
    }
    let mut group = c.benchmark_group("output");
    group.bench_function("slot_write", |b| {
        b.iter(|| {
            black_box(camera.send_with(|loan| {
                let id = loan.id();
                OutputFrame::neutral(loan).publish(id).ok()
            }))
        });
    });
    group.finish();
}

fn benches(c: &mut Criterion) {
    copy(c, "copy_rows_1280x720", ROW);
    copy(c, "copy_rows_1280x720_padded", ROW + 64);
    #[cfg(windows)]
    slot_write(c);
}

criterion_group!(copy_benches, benches);
criterion_main!(copy_benches);
