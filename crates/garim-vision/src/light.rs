// SPDX-License-Identifier: GPL-3.0-or-later
//! The skin slope of one face: how much brighter the face's skin is toward
//! the picture's right than toward its left, the input of the scene light
//! (ADR-0025's amendment; the rule that turns it into the mask's light is
//! `garim-core`'s `policy/light.rs`).
//!
//! At 63 skin landmarks (`samples.rs`: no eye, brow, lip or nostril point)
//! the 3 x 3 mean linear luminance is fitted as `c0 + c·n` against the
//! landmark's posed normal `n`, a least-squares fit of a light that adds
//! with the normal, with a ridge on the direction terms; the slope is
//! `c_x` over the mean luminance. The fit and its gating by visibility
//! follow the measuring build of 2026-12-18, whose constants these are.
//!
//! Invariants: reads only the frame's pixels inside the frame, allocates
//! nothing, keeps nothing between calls, logs nothing.

use garim_core::{FacePose, Frame, MESH_POINTS, MeshPoint, PixelFormat, SRGB_TO_LINEAR};

mod samples;

use samples::SAMPLES;

/// A sample whose posed normal points less toward the camera than this is
/// skipped: its skin is seen too obliquely.
const NORMAL_Z_MIN: f32 = 0.4;
/// The fewest samples a fit is made from.
const MIN_SAMPLES: usize = 12;
/// The ridge on each direction term, per sample.
const RIDGE: f64 = 0.01;
/// A sample whose centre pixel's 8-bit luma is under this is skipped: near
/// black says nothing about the light.
const NEAR_BLACK_LUMA: f32 = 10.0;

/// The face's left-to-right skin brightness slope: positive when the skin
/// is brighter toward the picture's right, per unit of the face normal's
/// sideways part, relative to the skin's mean luminance.
///
/// `pose` and `points` are the same face's in `frame` (the pose fitted to
/// those landmarks). A sample is skipped when its posed normal's z part is
/// under 0.4, when its landmark's rounded position does not hold a 3 x 3
/// patch wholly inside the frame (a non-finite position never does), or
/// when the centre pixel's byte luma is under 10.
///
/// `None` when fewer than 12 samples remain, when the fit cannot be solved,
/// when the mean luminance is not positive or the slope not finite. Never
/// panics, allocates nothing.
pub fn skin_slope(
    pose: &FacePose,
    points: &[MeshPoint; MESH_POINTS],
    frame: &Frame<'_>,
) -> Option<f32> {
    let PixelFormat::Bgra8 = frame.format();
    let rotation = pose.rotation();
    let mut fit = Fit::new();
    for &(id, normal) in &SAMPLES {
        let n = rotation.map(|row| row[0] * normal[0] + row[1] * normal[1] + row[2] * normal[2]);
        // The pose is finite, so `n` is.
        if n[2] < NORMAL_Z_MIN {
            continue;
        }
        let luminance = points.get(id).and_then(|p| patch_luminance(frame, p));
        if let Some(luminance) = luminance {
            fit.add(n, luminance);
        }
    }
    fit.slope()
}

/// The mean linear luminance of the 3 x 3 patch at the point's rounded
/// position; `None` when the patch is not wholly inside the frame or its
/// centre is near black.
fn patch_luminance(frame: &Frame<'_>, point: &MeshPoint) -> Option<f32> {
    let size = frame.size();
    let (x, y) = (point.x.round(), point.y.round());
    let (x_max, y_max) = (
        size.width().saturating_sub(2),
        size.height().saturating_sub(2),
    );
    // Written so that NaN fails: a non-finite position is never inside.
    if !(x >= 1.0 && y >= 1.0 && x <= x_max as f32 && y <= y_max as f32) {
        return None;
    }
    let (cx, cy) = (x as usize, y as u32);
    let &[b, g, r] = frame.row(cy)?.get(cx * 4..cx * 4 + 3)? else {
        return None;
    };
    let luma = 0.0722 * f32::from(b) + 0.7152 * f32::from(g) + 0.2126 * f32::from(r);
    if luma < NEAR_BLACK_LUMA {
        return None;
    }
    let mut sum = 0.0;
    for row in cy - 1..=cy + 1 {
        let pixels = frame.row(row)?.get((cx - 1) * 4..(cx + 2) * 4)?;
        for &[b, g, r, _] in pixels.as_chunks::<4>().0 {
            let linear = |v: u8| SRGB_TO_LINEAR[usize::from(v)];
            sum += 0.0722 * linear(b) + 0.7152 * linear(g) + 0.2126 * linear(r);
        }
    }
    Some(sum / 9.0)
}

/// The normal equations of `luminance ≈ c0 + c·n`, gathered sample by
/// sample, in `f64` on the stack.
struct Fit {
    /// `Σ a aᵀ` with `a = [1, n_x, n_y, n_z]`.
    gram: [[f64; 4]; 4],
    /// `Σ a · luminance`.
    moment: [f64; 4],
    count: usize,
}

impl Fit {
    fn new() -> Fit {
        Fit {
            gram: [[0.0; 4]; 4],
            moment: [0.0; 4],
            count: 0,
        }
    }

    fn add(&mut self, n: [f32; 3], luminance: f32) {
        let a = [1.0, f64::from(n[0]), f64::from(n[1]), f64::from(n[2])];
        let y = f64::from(luminance);
        for ((row, moment), ai) in self.gram.iter_mut().zip(&mut self.moment).zip(a) {
            *moment += ai * y;
            for (entry, aj) in row.iter_mut().zip(a) {
                *entry += ai * aj;
            }
        }
        self.count += 1;
    }

    /// `c_x` over the mean luminance (the mean is `moment[0] / count`).
    fn slope(mut self) -> Option<f32> {
        if self.count < MIN_SAMPLES {
            return None;
        }
        let count = self.count as f64;
        for (k, row) in self.gram.iter_mut().enumerate().skip(1) {
            row[k] += RIDGE * count;
        }
        let c = cholesky_solve(&self.gram, &self.moment)?;
        let mean = self.moment[0] / count;
        let slope = (c[1] / mean) as f32;
        (mean > 0.0 && slope.is_finite()).then_some(slope)
    }
}

/// Solves `m x = b` for a symmetric `m` by its Cholesky factor `m = L Lᵀ`;
/// `None` when `m` is not positive definite (or holds a NaN).
fn cholesky_solve(m: &[[f64; 4]; 4], b: &[f64; 4]) -> Option<[f64; 4]> {
    let mut l = [[0.0_f64; 4]; 4];
    for i in 0..4 {
        for j in 0..=i {
            let s: f64 = (0..j).map(|k| l[i][k] * l[j][k]).sum();
            let v = m[i][j] - s;
            if i != j {
                l[i][j] = v / l[j][j];
            } else if v > 0.0 {
                l[i][i] = v.sqrt();
            } else {
                // Not positive definite, or a NaN.
                return None;
            }
        }
    }
    let mut y = [0.0_f64; 4];
    for i in 0..4 {
        let s: f64 = (0..i).map(|k| l[i][k] * y[k]).sum();
        y[i] = (b[i] - s) / l[i][i];
    }
    let mut x = [0.0_f64; 4];
    for i in (0..4).rev() {
        let s: f64 = (i + 1..4).map(|k| l[k][i] * x[k]).sum();
        x[i] = (y[i] - s) / l[i][i];
    }
    Some(x)
}

#[cfg(test)]
mod tests;
