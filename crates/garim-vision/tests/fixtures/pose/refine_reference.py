# SPDX-License-Identifier: GPL-3.0-or-later
"""An independent float32 implementation of the pose refinement in `src/pose/refine.rs`, written apart from
the Rust port: MediaPipe's 33 weighted canonical points and weights, an undamped Gauss-Newton step with a
left-multiplied rotation increment (the unit quaternion (1, d / 2) normalised) and the translation, the scale
kept, the analytic Jacobian and an own 6x6 Cholesky, three steps. Every array is float32, and sums over
points are sequential, as a Rust loop adds them.

Used once (2026-12-05) to pin the six expected results of
`refinement_matches_the_float32_reference_on_the_fixtures`; not run by the tests. Needs NumPy only, the two
fixture files beside it, and MediaPipe's `geometry_pipeline_metadata_landmarks.pbtxt` (for the 33 ids,
weights and canonical vertices; the commit is in `../SOURCES.md`).

usage: python -I refine_reference.py <geometry_pipeline_metadata_landmarks.pbtxt>
Prints the Rust constants: rotation (row-major) and translation (cm), started from MediaPipe's matrix in the
fixture.
"""
import os
import re
import sys

import numpy as np

F = np.float32
TAN = F(0.61280078)  # tan(31.5 degrees) as MediaPipe computes it
NEAR = F(1.0)
ROWS = ['axis_006', 'offcentre_075', 'offaxis_h+30_v+10_yaw+0_pitch+0', 'offaxis_h-35_v-18_yaw+0_pitch+0',
        'offaxis_h+35_v+0_yaw+30_pitch+0', 'offaxis_h-20_v+0_yaw+0_pitch-15']


def canonical(pbtxt):
    """The 33 weighted ids, their canonical vertices (cm) and weights, as float32."""
    text = open(pbtxt).read()
    vertices = np.array([float(v) for v in re.findall(r'vertex_buffer:\s*([-0-9.eE+]+)', text)]).reshape(468, 5)
    basis = re.findall(r'landmark_id:\s*(\d+)\s+weight:\s*([-0-9.eE+]+)', text)
    ids = [int(i) for i, _ in basis]
    return ids, vertices[ids, :3].astype(F), np.array([float(w) for _, w in basis], F)


def fixtures(path):
    """id -> (width, height, MediaPipe's 4x4 matrix, landmarks in frame pixels)."""
    lines = [line for line in open(path).read().split('\n') if line and not line.startswith('#')]
    out, i = {}, 0
    while i < len(lines):
        _, name, width, height = lines[i].split()
        width, height = int(width), int(height)
        matrix = np.eye(4)
        matrix[:3] = np.array(lines[i + 1].split(), float).reshape(3, 4)
        landmarks = np.array([line.split() for line in lines[i + 3:i + 481]], F) * np.array([width, height, width], F)
        out[name] = (width, height, matrix, landmarks)
        i += 481
    return out


def to_screen(xy, width, height):
    """Frame pixels -> near-plane coordinates (MediaPipe's ProjectXY, x and y)."""
    h = F(2) * NEAR * TAN
    w = (F(width) * h) / F(height)
    x = (xy[:, 0] / F(width)) * w + (F(-0.5) * w)
    y = (F(1) - xy[:, 1] / F(height)) * h + (F(-0.5) * h)
    return np.stack([x, y], 1).astype(F)


def cholesky_solve(n, b):
    """Solves n x = b for a symmetric 6x6 n; None when a pivot is not positive and finite."""
    lower = np.zeros((6, 6), F)
    for j in range(6):
        d = n[j, j]
        for k in range(j):
            d = F(d - lower[j, k] * lower[j, k])
        if not (d > F(0)) or not np.isfinite(d):
            return None
        lower[j, j] = F(np.sqrt(d))
        for i in range(j + 1, 6):
            v = n[i, j]
            for k in range(j):
                v = F(v - lower[i, k] * lower[j, k])
            lower[i, j] = F(v / lower[j, j])
    y = np.zeros(6, F)
    for i in range(6):
        v = b[i]
        for k in range(i):
            v = F(v - lower[i, k] * y[k])
        y[i] = F(v / lower[i, i])
    x = np.zeros(6, F)
    for i in reversed(range(6)):
        v = y[i]
        for k in range(i + 1, 6):
            v = F(v - lower[k, i] * x[k])
        x[i] = F(v / lower[i, i])
    return x


def increment(d):
    """The rotation of the unit quaternion (1, d / 2) normalised."""
    h = d * F(0.5)
    n = F(np.sqrt(F(1) + h[0] * h[0] + h[1] * h[1] + h[2] * h[2]))
    w, x, y, z = F(1) / n, h[0] / n, h[1] / n, h[2] / n
    return np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - w * z), 2 * (x * z + w * y)],
                     [2 * (x * y + w * z), 1 - 2 * (x * x + z * z), 2 * (y * z - w * x)],
                     [2 * (x * z - w * y), 2 * (y * z + w * x), 1 - 2 * (x * x + y * y)]], F)


def refine(start, observed, points, weights, steps=3):
    """`start` (4x4, sR | t) refined against `observed` (near-plane x, y); returns (R, t) or None."""
    scale = F(np.linalg.norm(start[:3, 0]))
    rotation = (start[:3, :3] / np.linalg.norm(start[:3, 0])).astype(F)
    translation = start[:3, 3].astype(F).copy()
    for step in range(steps + 1):
        a = (points @ rotation.T) * scale
        p = a + translation
        if not (np.all(np.isfinite(p)) and np.all(-p[:, 2] > NEAR)):
            return None
        if step == steps:
            break
        iz = F(1) / p[:, 2]
        ru = -NEAR * p[:, 0] * iz - observed[:, 0]
        rv = -NEAR * p[:, 1] * iz - observed[:, 1]
        zero = np.zeros_like(iz)
        gu = np.stack([-NEAR * iz, zero, NEAR * p[:, 0] * iz * iz], 1)
        gv = np.stack([zero, -NEAR * iz, NEAR * p[:, 1] * iz * iz], 1)
        ju = np.concatenate([np.cross(a, gu).astype(F), gu], 1)
        jv = np.concatenate([np.cross(a, gv).astype(F), gv], 1)
        normal = np.cumsum(weights[:, None, None] * (ju[:, :, None] * ju[:, None, :] + jv[:, :, None] * jv[:, None, :]),
                           axis=0, dtype=F)[-1]
        gradient = np.cumsum(weights[:, None] * (ju * ru[:, None] + jv * rv[:, None]), axis=0, dtype=F)[-1]
        x = cholesky_solve(normal, -gradient)
        if x is None or not np.all(np.isfinite(x)):
            return None
        rotation = (increment(x[:3]) @ rotation).astype(F)
        translation = (translation + x[3:]).astype(F)
    return rotation, translation


def main():
    ids, points, weights = canonical(sys.argv[1])
    here = os.path.dirname(os.path.abspath(__file__))
    rows = {**fixtures(os.path.join(here, 'face_pose_mediapipe.txt')),
            **fixtures(os.path.join(here, 'face_pose_offaxis.txt'))}
    for name in ROWS:
        width, height, matrix, landmarks = rows[name]
        rotation, translation = refine(matrix, to_screen(landmarks[ids, :2], width, height), points, weights)
        number = lambda v: repr(float(v))  # noqa: E731
        print('    (\n        "%s",\n        [%s],\n        [%s],\n    ),' % (
            name, ', '.join('[%s]' % ', '.join(number(v) for v in row) for row in rotation),
            ', '.join(number(v) for v in translation)))


if __name__ == '__main__':
    main()
