// SPDX-License-Identifier: GPL-3.0-or-later
//! The pose fixtures (`tests/fixtures/pose/`, described in
//! `tests/fixtures/SOURCES.md`), parsed. Shared by the pose unit tests, the
//! pose allocation test and the pose benchmark.
//!
//! Read with `str::lines`, which also ends a line at `\r\n`, so a checkout
//! with Windows line endings parses the same.

use garim_core::{FrameSize, MESH_POINTS, MeshPoint};

/// MediaPipe on 83 renders of the canonical face near the picture's centre.
pub const CENTRED: &str = include_str!("../fixtures/pose/face_pose_mediapipe.txt");
/// MediaPipe on 59 renders: 54 of the canonical face 20 to 35 degrees off
/// the camera's axis, then the five hardest turned rows of a wider grid.
pub const OFF_AXIS: &str = include_str!("../fixtures/pose/face_pose_offaxis.txt");

/// One render: MediaPipe's landmarks and matrix, and the pose it was
/// rendered at.
pub struct Fixture {
    pub id: String,
    pub size: FrameSize,
    /// The top three rows of MediaPipe's facial transformation matrix.
    pub mediapipe: [[f64; 4]; 3],
    /// The top three rows of the applied pose `[R | t]`.
    pub applied: [[f64; 4]; 3],
    /// MediaPipe's landmarks in frame pixels.
    pub landmarks: [MeshPoint; MESH_POINTS],
}

fn rows(line: &str) -> [[f64; 4]; 3] {
    let numbers: Vec<f64> = line
        .split_whitespace()
        .map(|v| v.parse().unwrap())
        .collect();
    assert_eq!(numbers.len(), 12, "{line}");
    std::array::from_fn(|i| std::array::from_fn(|j| numbers[4 * i + j]))
}

/// Every fixture of `text`. Panics on a malformed file.
pub fn parse(text: &str) -> Vec<Fixture> {
    let mut lines = text.lines().filter(|l| !l.starts_with('#'));
    let mut out = Vec::new();
    while let Some(header) = lines.next() {
        let parts: Vec<&str> = header.split_whitespace().collect();
        assert_eq!((parts.len(), parts[0]), (4, "fixture"), "{header}");
        let (width, height): (u32, u32) = (parts[2].parse().unwrap(), parts[3].parse().unwrap());
        let mediapipe = rows(lines.next().unwrap());
        let applied = rows(lines.next().unwrap());
        let mut landmarks = [MeshPoint {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        }; MESH_POINTS];
        for point in &mut landmarks {
            let v: Vec<f32> = lines
                .next()
                .unwrap()
                .split_whitespace()
                .map(|v| v.parse().unwrap())
                .collect();
            let (w, h) = (width as f32, height as f32);
            *point = MeshPoint {
                x: v[0] * w,
                y: v[1] * h,
                z: v[2] * w,
            };
        }
        out.push(Fixture {
            id: parts[1].to_string(),
            size: FrameSize::new(width, height).unwrap(),
            mediapipe,
            applied,
            landmarks,
        });
    }
    out
}
