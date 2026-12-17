// SPDX-License-Identifier: GPL-3.0-or-later
//! MEASUREMENT ONLY (branch `measure/matte-temporal`, never merged): the
//! cost of candidate C's blur alone (`matte-edge-product-plan.md`, draft 2;
//! `edge-step1/NOTE.md`, measure 6). One criterion group: the product's
//! `matte_alpha` with its bounds, and the in-place 1-2-1 blur followed by
//! it, at both matte sizes, on synthetic probabilities (a soft-edged
//! ellipse). The blur works in place, so each iteration is handed a fresh
//! copy of the probabilities, made outside the timed part.

use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use garim_app::pipeline::matte_measure::{blur_121_in_place, matte_alpha_of};
use garim_vision::SegmenterKind;

/// A soft-edged ellipse of probabilities filling the matte.
fn probabilities(kind: SegmenterKind) -> Vec<f32> {
    let (w, h) = (kind.width(), kind.height());
    (0..w * h)
        .map(|i| {
            let (x, y) = (
                (i % w) as f32 / w as f32 - 0.5,
                (i / w) as f32 / h as f32 - 0.5,
            );
            let r = (x * x / 0.09 + y * y / 0.16).sqrt();
            (1.0 - (r - 1.0) * 8.0).clamp(0.0, 1.0)
        })
        .collect()
}

fn matte_edge(c: &mut Criterion) {
    let mut group = c.benchmark_group("matte_edge");
    for kind in [SegmenterKind::Landscape, SegmenterKind::Multiclass] {
        let (w, h) = (kind.width(), kind.height());
        let p = probabilities(kind);
        let mut alpha = vec![0u8; w * h];
        group.bench_function(format!("alpha_{w}x{h}"), |b| {
            b.iter(|| matte_alpha_of(black_box(&p), &mut alpha, kind));
        });
        group.bench_function(format!("blur_alpha_{w}x{h}"), |b| {
            b.iter_batched_ref(
                || p.clone(),
                |field| {
                    blur_121_in_place(black_box(field), w, h);
                    matte_alpha_of(field, &mut alpha, kind);
                },
                BatchSize::SmallInput,
            );
        });
    }
    group.finish();
}

criterion_group!(benches, matte_edge);
criterion_main!(benches);
