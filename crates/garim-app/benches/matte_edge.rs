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

/// `n` pseudo-random values in [0, 1), multiples of 2^-24: none is
/// subnormal.
fn random(n: usize) -> Vec<f32> {
    let mut seed = 0x9e37_79b9_u32;
    (0..n)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / (1u32 << 24) as f32
        })
        .collect()
}

/// One real run's probabilities of `kind`, little-endian f32, from the
/// scratch file named by `GARIM_MATTE_EDGE_PLANE_LANDSCAPE` or
/// `GARIM_MATTE_EDGE_PLANE_MULTICLASS` (written by step 1's run); `None`
/// when unset or of the wrong length.
fn real_plane(kind: SegmenterKind) -> Option<Vec<f32>> {
    let name = match kind {
        SegmenterKind::Landscape => "GARIM_MATTE_EDGE_PLANE_LANDSCAPE",
        SegmenterKind::Multiclass => "GARIM_MATTE_EDGE_PLANE_MULTICLASS",
    };
    let bytes = std::fs::read(std::env::var(name).ok()?).ok()?;
    let plane: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    (plane.len() == kind.len()).then_some(plane)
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
        let blur_alone = |name: String, field: &[f32], group: &mut criterion::BenchmarkGroup<_>| {
            group.bench_function(name, |b| {
                b.iter_batched_ref(
                    || field.to_vec(),
                    |field| blur_121_in_place(black_box(field), w, h),
                    BatchSize::SmallInput,
                );
            });
        };
        blur_alone(format!("blur_{w}x{h}_random"), &random(w * h), &mut group);
        match real_plane(kind) {
            Some(real) => blur_alone(format!("blur_{w}x{h}_real"), &real, &mut group),
            None => eprintln!("no real plane for {w}x{h}: blur_{w}x{h}_real not run"),
        }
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
