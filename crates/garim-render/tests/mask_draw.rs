// SPDX-License-Identifier: GPL-3.0-or-later
//! Golden images of the 3D mask's draw on the synthetic mask of
//! `garim_render::hooks` (no drawing of a face; `tests/fixtures/SOURCES.md`)
//! over the generated pattern, at 160x90. Stored as binary PAM (`P7`,
//! RGB_ALPHA) under `tests/snapshots/`.
//!
//! No tolerance: the draw uses integer arithmetic and `f32` basic
//! operations and square root only, so its output is bit-identical on
//! every platform and any changed byte is a changed look.

#![expect(
    clippy::unwrap_used,
    reason = "test setup; a failed setup fails the test"
)]

use garim_core::{FacePose, FrameBuffer, FrameSize, PixelFormat};
use garim_render::hooks::MaskBench;

fn size() -> FrameSize {
    FrameSize::new(160, 90).unwrap()
}

/// A gradient xor a hash per channel, alpha 0x80.
fn pattern() -> FrameBuffer {
    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    for (i, byte) in buffer.frame_mut().plane_mut().0.iter_mut().enumerate() {
        let h = (i as u32).wrapping_mul(0x9E37_79B1);
        *byte = if i % 4 == 3 {
            0x80
        } else {
            (i as u8) ^ (h >> 24) as u8
        };
    }
    buffer
}

fn turned(degrees: f32, translation: [f32; 3]) -> FacePose {
    // Rotations about the vertical axis by angles whose sine and cosine
    // are written out, so no trigonometry runs in the test.
    let (s, c) = match degrees as i32 {
        0 => (0.0, 1.0),
        45 => (0.707_106_77, 0.707_106_77),
        -20 => (-0.342_020_14, 0.939_692_6),
        _ => unreachable!("an angle the goldens do not use"),
    };
    FacePose::new(
        [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
        translation,
        1.0,
    )
    .unwrap()
}

fn pam(out: &mut FrameBuffer) -> Vec<u8> {
    let (width, height) = (out.size().width(), out.size().height());
    let header = format!(
        "P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n"
    );
    let mut bytes = header.into_bytes();
    for px in out.frame_mut().plane_mut().0.as_chunks::<4>().0 {
        bytes.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    bytes
}

fn golden(name: &str, poses: &[FacePose]) {
    let mut bench = MaskBench::new(size()).unwrap();
    let mut out = pattern();
    let opaque = bench.draw(poses, &mut out.frame_mut()).unwrap();
    assert!(opaque > 0, "{name}: nothing drawn");
    insta::with_settings!({ snapshot_path => "snapshots", prepend_module_to_snapshot => false }, {
        insta::assert_binary_snapshot!(&format!("{name}.pam"), pam(&mut out));
    });
}

#[test]
fn mask_drawn_frontal() {
    golden("mask_drawn_frontal", &[turned(0.0, [0.0, 0.0, -15.0])]);
}

#[test]
fn mask_drawn_yaw_45() {
    golden("mask_drawn_yaw_45", &[turned(45.0, [0.0, 0.0, -15.0])]);
}

#[test]
fn mask_drawn_partly_outside() {
    golden(
        "mask_drawn_partly_outside",
        &[turned(0.0, [-13.0, 2.0, -14.0])],
    );
}

#[test]
fn mask_drawn_two_faces() {
    golden(
        "mask_drawn_two_faces",
        // Far to near, the order `MaskBench::draw` draws in.
        &[
            turned(-20.0, [4.0, -1.0, -22.0]),
            turned(0.0, [-3.0, 0.0, -14.0]),
        ],
    );
}
