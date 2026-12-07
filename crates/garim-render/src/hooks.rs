// SPDX-License-Identifier: GPL-3.0-or-later
//! A synthetic mask shape for this crate's allocation test and benchmarks,
//! in place of the dental shape (`MaskShape::dental()`) until the mask's
//! rasteriser adds rows on the real mesh. Built only with the test-only
//! `test-hooks` feature.

use crate::MaskShape;
use crate::mask_geometry::{HeadProxy, MaskMesh};

/// Columns and rows of [`bent_grid_shape`]'s vertices: 35 x 69 = 2,415
/// vertices and 2 x 34 x 68 = 4,624 triangles, the dental mesh's counts
/// (ADR-0025).
const COLUMNS: u16 = 35;
const ROWS: u16 = 69;

/// A 14 x 10 cm grid of the dental mesh's size, bent about the vertical
/// axis (z = -x^2 / 8), counter-clockwise from the front, centred on the
/// canonical origin, with the head proxy the measurement used (ADR-0025).
/// The mesh is leaked: a shape holds `'static` slices, as the compiled
/// asset's are; call it once per test or benchmark.
///
/// `None` only if the shape's own checks refuse it, which a test reports.
pub fn bent_grid_shape() -> Option<MaskShape> {
    let mut positions = Vec::new();
    for j in 0..ROWS {
        for i in 0..COLUMNS {
            let x = -7.0 + 14.0 * f32::from(i) / f32::from(COLUMNS - 1);
            let y = -5.0 + 10.0 * f32::from(j) / f32::from(ROWS - 1);
            positions.push([x, y, -x * x / 8.0]);
        }
    }
    let mut triangles = Vec::new();
    for j in 0..ROWS - 1 {
        for i in 0..COLUMNS - 1 {
            let (a, b) = (j * COLUMNS + i, j * COLUMNS + i + 1);
            let (c, d) = (b + COLUMNS, a + COLUMNS);
            triangles.push([a, b, c]);
            triangles.push([a, c, d]);
        }
    }
    let mesh = MaskMesh::new(Vec::leak(positions), Vec::leak(triangles))?;
    let proxy = HeadProxy::new([0.0, -0.75, -2.5], [7.15, 11.5, 6.9])?;
    MaskShape::new(mesh, proxy)
}
