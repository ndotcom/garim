// SPDX-License-Identifier: GPL-3.0-or-later
//! The matte thread's per-plane steps at both model kinds' sizes, 256x144
//! and 256x256: the closing and erosion, the blur, the smoothstep, and the
//! three in order (`chain`), as one run's probabilities go through them.
//!
//! The steps are internal to the pipeline, so their source file is compiled
//! into this benchmark (as `benches/preview.rs` does with the preview's).
//! The plane is made here: a filled ellipse with a soft ramp at its edge,
//! so that every pass meets both flat regions and an outline. Each
//! iteration works on a fresh copy, made outside the timed part.

#[path = "../src/pipeline/matte_plane.rs"]
mod matte_plane;

use std::hint::black_box;

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};

/// The smoothstep's bounds of both kinds.
const BOUNDS: (f32, f32) = (0.30, 0.55);

/// A `width` x `height` plane: 1 inside an ellipse of 0.3 the width and
/// 0.4 the height across its half-axes, falling linearly to 0 over a ramp
/// from 0.9 to 1.1 of its normalised radius.
fn ellipse(width: usize, height: usize) -> Vec<f32> {
    let (cx, cy) = (width as f32 / 2.0, height as f32 / 2.0);
    let (rx, ry) = (width as f32 * 0.3, height as f32 * 0.4);
    (0..width * height)
        .map(|i| {
            let dx = ((i % width) as f32 - cx) / rx;
            let dy = ((i / width) as f32 - cy) / ry;
            ((1.1 - (dx * dx + dy * dy).sqrt()) / 0.2).clamp(0.0, 1.0)
        })
        .collect()
}

fn steps(c: &mut Criterion) {
    let mut group = c.benchmark_group("matte_plane");
    for (width, height) in [(256, 144), (256, 256)] {
        let plane = ellipse(width, height);
        let size = format!("{width}x{height}");
        group.bench_function(format!("close_then_erode/{size}"), |b| {
            b.iter_batched_ref(
                || plane.clone(),
                |p| matte_plane::close_then_erode(black_box(p), width, height),
                BatchSize::SmallInput,
            );
        });
        group.bench_function(format!("blur_probabilities/{size}"), |b| {
            b.iter_batched_ref(
                || plane.clone(),
                |p| matte_plane::blur_probabilities(black_box(p), width, height),
                BatchSize::SmallInput,
            );
        });
        group.bench_function(format!("matte_alpha/{size}"), |b| {
            b.iter_batched_ref(
                || (plane.clone(), vec![0_u8; width * height]),
                |(p, alpha)| matte_plane::matte_alpha(black_box(p), alpha, BOUNDS),
                BatchSize::SmallInput,
            );
        });
        group.bench_function(format!("chain/{size}"), |b| {
            b.iter_batched_ref(
                || (plane.clone(), vec![0_u8; width * height]),
                |(p, alpha)| {
                    matte_plane::close_then_erode(black_box(p), width, height);
                    matte_plane::blur_probabilities(p, width, height);
                    matte_plane::matte_alpha(p, alpha, BOUNDS);
                },
                BatchSize::SmallInput,
            );
        });
    }
    group.finish();
}

criterion_group!(benches, steps);
criterion_main!(benches);
