// SPDX-License-Identifier: GPL-3.0-or-later
//! Golden images: one per style under `Covered`, one `Holding`, the strong
//! blur and the whole-frame cover, at 160x90 on the generated pattern
//! (`tests/fixtures/SOURCES.md`). Stored as binary PAM (`P7`, RGB_ALPHA)
//! under `tests/snapshots/`, so standard image tools open them.
//!
//! No tolerance: the renderer uses integer arithmetic only, so its output is
//! bit-identical on every platform and any changed byte is a changed look.

use garim_core::{CoverStyle, FaceLostSetting, FrameBuffer, PolicyOutput, WholeFrameFill};

use crate::common::*;

/// The picture as PAM bytes, RGBA.
fn pam(out: &FrameBuffer) -> Vec<u8> {
    let (width, height) = (out.size().width(), out.size().height());
    let header = format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    );
    let mut bytes = header.into_bytes();
    for (x, y) in positions(whole(out)) {
        let [b, g, r, a] = pixel(out, x, y);
        bytes.extend_from_slice(&[r, g, b, a]);
    }
    bytes
}

/// Two faces, one of them cut by the right edge.
const FACES: [garim_core::PixelRect; 2] = [
    garim_core::PixelRect {
        x: 20,
        y: 15,
        width: 40,
        height: 48,
    },
    garim_core::PixelRect {
        x: 120,
        y: 30,
        width: 40,
        height: 50,
    },
];

fn golden(name: &str, style: CoverStyle, policy: PolicyOutput) {
    let camera = pattern(size(160, 90));
    let out = draw_with(settings(style), &camera, policy, &FACES);
    insta::with_settings!({ snapshot_path => "../snapshots", prepend_module_to_snapshot => false }, {
        insta::assert_binary_snapshot!(&format!("{name}.pam"), pam(&out));
    });
}

#[test]
fn golden_whole_face() {
    golden(
        "covered_whole_face",
        CoverStyle::WholeFace,
        PolicyOutput::Covered,
    );
}

#[test]
fn golden_mosaic() {
    golden("covered_mosaic", CoverStyle::Mosaic, PolicyOutput::Covered);
}

#[test]
fn golden_mask_before_its_artwork() {
    golden("covered_mask", CoverStyle::Mask, PolicyOutput::Covered);
}

#[test]
fn golden_emoji_before_its_artwork() {
    golden("covered_emoji", CoverStyle::Emoji, PolicyOutput::Covered);
}

#[test]
fn golden_holding() {
    golden("holding_mosaic", CoverStyle::Mosaic, PolicyOutput::Holding);
}

#[test]
fn golden_strong_blur() {
    let policy = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
    golden("strong_blur", CoverStyle::Mosaic, policy);
}

#[test]
fn golden_whole_frame_cover() {
    let fill = FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid);
    golden(
        "whole_frame_cover",
        CoverStyle::Mosaic,
        PolicyOutput::FaceNotFound(fill),
    );
}
