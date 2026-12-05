# SPDX-License-Identifier: GPL-3.0-or-later
# Writes the landmark fixtures (<name>.png and <name>.txt) of tests/landmark_parity.rs: synthetic
# renders of MediaPipe's canonical face mesh (../pose/render_synth.py), each with the crop computed
# here and MediaPipe Face Landmarker's 478 landmarks on it. Needs MediaPipe's Python wheel (1.3.0),
# OpenCV and NumPy; CI does not run it. See ../SOURCES.md.
# usage: GARIM_POSE_PBTXT=<geometry_pipeline_metadata_landmarks.pbtxt> \
#        python -I make_fixtures.py <face_landmarker.task> <output directory>
#
# How the reference is taken: VIDEO mode, one face, the same render fed five times. The crop is
# computed from the fourth frame's output landmarks by MediaPipe's own rule for the next frame's
# rectangle (face_landmarks_detector_graph.cc @3a2602c8, lines 140-156 and 339-371: the bounds of all
# landmarks, the rotation from point 33 to point 263, the long side squared, times 1.5), and the
# reference is the fifth frame's output. MediaPipe builds its next crop from its raw landmarks and
# smooths only its output (face_landmarker_graph.cc, lines 462-467), with a One Euro filter whose
# weight on a new value is about 0.01 for a still face at 30 frames a second
# (face_landmarks_detector_graph.cc, ConfigureLandmarksSmoothingCalculator). Frames 33 ms apart would
# leave the output lagging the model's by up to a pixel after five frames (measured: 0.1 px mean even
# after 40). The frames are therefore SPACING_MS apart: the filter's weight on a new value is then
# above 0.9996, so each output is the model's own on the crop taken from the frame before (measured
# with OpenCV's warp in place of MediaPipe's: 0.012 to 0.040 px mean; at 100 s apart the two
# fixtures leaving the frame, whose crops still move by 2.5 px a frame, kept 0.07 px of lag).
import math
import os
import sys

import cv2
import numpy as np

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'pose'))
import render_synth as rs  # noqa: E402

W, H = 1280, 720
FRAMES = 5
# 10,000 s between frames, so the output smoothing keeps almost nothing of the previous frame.
SPACING_MS = 10_000_000

HEADER = """\
# A landmark fixture of garim-vision (tests/landmark_parity.rs); made by make_fixtures.py, see SOURCES.md.
# The picture beside this file is a synthetic render of MediaPipe's canonical face mesh with a cartoon
# texture drawn in code. No photograph, no person.
#   size <width> <height>
#   crop <centre x> <centre y> <width> <height> <rotation>: frame pixels (pixel k's centre at k) and
#        radians, positive clockwise on the screen
#   478 lines "x y z": MediaPipe Face Landmarker 1.3.0's landmarks (VIDEO mode, fifth frame, 10,000 s apart),
#        normalised (x / width, y / height, z scaled like x)
"""


def rot(yaw, pitch, roll):
    ry, rx, rz = (math.radians(a) for a in (yaw, -pitch, roll))
    Ry = np.array([[math.cos(ry), 0, math.sin(ry)], [0, 1, 0], [-math.sin(ry), 0, math.cos(ry)]])
    Rx = np.array([[1, 0, 0], [0, math.cos(rx), -math.sin(rx)], [0, math.sin(rx), math.cos(rx)]])
    Rz = np.array([[math.cos(rz), -math.sin(rz), 0], [math.sin(rz), math.cos(rz), 0], [0, 0, 1]])
    return Ry @ Rx @ Rz


def projected_box(R, t):
    """The bounding box (x0, y0, x1, y1) of the 468 vertices projected as render_synth does."""
    P = rs.V @ R.T + t
    f = rs.focal(H)
    z = -P[:, 2]
    u, v = W / 2 + f * P[:, 0] / z, H / 2 - f * P[:, 1] / z
    return u.min(), v.min(), u.max(), v.max()


def outside(R, t, edge):
    """The fraction of the projected box's width (or height) beyond `edge` of the frame."""
    x0, y0, x1, y1 = projected_box(R, t)
    return {'right': (x1 - W) / (x1 - x0), 'left': -x0 / (x1 - x0),
            'top': -y0 / (y1 - y0), 'bottom': (y1 - H) / (y1 - y0)}[edge]


def leaving(R, edge, fraction, z=-40.0):
    """A translation that leaves `fraction` of the face beyond `edge`, by bisection along that axis."""
    axis, sign = {'right': (0, 1), 'left': (0, -1), 'top': (1, 1), 'bottom': (1, -1)}[edge]
    lo, hi = 0.0, 60.0
    for _ in range(60):
        mid = 0.5 * (lo + hi)
        t = np.array([0.0, 0.0, z]); t[axis] = sign * mid
        lo, hi = (mid, hi) if outside(R, t, edge) < fraction else (lo, mid)
    t = np.array([0.0, 0.0, z]); t[axis] = sign * 0.5 * (lo + hi)
    return t


def poses():
    t0 = np.array([0.0, 0.0, -40.0])
    out = [('frontal', rot(0, 0, 0), t0)]
    for name, angles in (('yaw_p40', (40, 0, 0)), ('yaw_m40', (-40, 0, 0)),
                         ('pitch_p30', (0, 30, 0)), ('pitch_m30', (0, -30, 0)),
                         ('roll_p45', (0, 0, 45)), ('roll_m45', (0, 0, -45)),
                         ('mixed_a', (25, -15, 10)), ('mixed_b', (-30, 20, -20)),
                         ('mixed_c', (15, 25, 30))):
        out.append((name, rot(*angles), t0))
    for name, angles, edge, fraction in (('leaving_right_10', (10, 0, 0), 'right', 0.10),
                                         ('leaving_top_20', (0, -10, 5), 'top', 0.20),
                                         ('leaving_bottom_30', (-15, 0, -10), 'bottom', 0.30)):
        R = rot(*angles)
        out.append((name, R, leaving(R, edge, fraction)))
    return out


def landmarker(task):
    from mediapipe.tasks.python import BaseOptions
    from mediapipe.tasks.python.vision import FaceLandmarker, FaceLandmarkerOptions, RunningMode
    opts = FaceLandmarkerOptions(base_options=BaseOptions(model_asset_path=task),
                                 running_mode=RunningMode.VIDEO, num_faces=1,
                                 output_face_blendshapes=False,
                                 output_facial_transformation_matrixes=False)
    return FaceLandmarker.create_from_options(opts)


def next_crop(points):
    """MediaPipe's rectangle for the next frame from normalised landmarks, in frame pixels."""
    xs, ys = points[:, 0], points[:, 1]
    cx, cy = 0.5 * (xs.min() + xs.max()), 0.5 * (ys.min() + ys.max())
    w, h = xs.max() - xs.min(), ys.max() - ys.min()
    x0, y0 = points[33, 0] * W, points[33, 1] * H
    x1, y1 = points[263, 0] * W, points[263, 1] * H
    angle = 0.0 - math.atan2(-(y1 - y0), x1 - x0)
    angle = angle - 2 * math.pi * math.floor((angle + math.pi) / (2 * math.pi))
    side = max(w * W, h * H) * 1.5
    return cx * W, cy * H, side, side, angle


def f32(v):
    """The shortest decimal that reads back as the same f32."""
    return str(np.float32(v))


def make(task, outdir, name, R, t):
    import mediapipe as mp
    rgb, _ = rs.render(R, t, W, H)
    rgb = np.ascontiguousarray(rgb)
    lmk = landmarker(task)
    results = []
    for k in range(FRAMES):
        res = lmk.detect_for_video(mp.Image(image_format=mp.ImageFormat.SRGB, data=rgb), SPACING_MS * k)
        if not res.face_landmarks:
            sys.exit(f'no face found on {name}, frame {k}')
        results.append(np.array([[p.x, p.y, p.z] for p in res.face_landmarks[0]], np.float64))
    lmk.close()
    crop = next_crop(results[FRAMES - 2])
    cv2.imwrite(os.path.join(outdir, f'{name}.png'), cv2.cvtColor(rgb, cv2.COLOR_RGB2BGR),
                [cv2.IMWRITE_PNG_COMPRESSION, 9])
    with open(os.path.join(outdir, f'{name}.txt'), 'w', newline='\n') as out:
        out.write(HEADER)
        out.write(f'size {W} {H}\n')
        out.write('crop ' + ' '.join(f32(v) for v in crop) + '\n')
        for x, y, z in results[FRAMES - 1]:
            out.write(f'{f32(x)} {f32(y)} {f32(z)}\n')
    drift = np.abs(results[FRAMES - 1][:, :2] - results[FRAMES - 2][:, :2]) * [W, H]
    print(f'{name}: largest change from the fourth frame {drift.max():.3f} px', flush=True)


if __name__ == '__main__':
    task, outdir = sys.argv[1], sys.argv[2]
    for name, R, t in poses():
        make(task, outdir, name, R, t)
