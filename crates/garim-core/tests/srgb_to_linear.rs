// SPDX-License-Identifier: GPL-3.0-or-later
//! `SRGB_TO_LINEAR` is the sRGB decode of every 8-bit value, rounded to the
//! nearest `f32`, so the drawing and the scene-light estimate decode alike.

use garim_core::SRGB_TO_LINEAR;

/// The sRGB decode, written out here apart from the product's table.
fn decode(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

#[test]
fn the_lin_table_equals_the_srgb_decode() {
    for (v, &entry) in SRGB_TO_LINEAR.iter().enumerate() {
        let exact = decode(v as u8);
        let rounded = exact as f32;
        assert_eq!(entry.to_bits(), rounded.to_bits(), "entry {v}");
        if exact > 0.0 {
            // Far from a rounding midpoint, so a last-place difference
            // between two platforms' `powf` cannot move the entry.
            let f = f64::from(rounded);
            let up = f64::from(f32::from_bits(rounded.to_bits() + 1));
            let down = f64::from(f32::from_bits(rounded.to_bits() - 1));
            let gap = (exact - (f + up) / 2.0)
                .abs()
                .min((exact - (f + down) / 2.0).abs());
            assert!(gap > 1e-12 * exact, "entry {v} lies near a midpoint");
        }
    }
}
