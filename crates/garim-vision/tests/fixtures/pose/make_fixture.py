# SPDX-License-Identifier: GPL-3.0-or-later
# Writes the pose fixtures (face_pose_mediapipe.txt, face_pose_offaxis.txt) from synthetic renders of
# MediaPipe's canonical face mesh (render_synth.py) and MediaPipe Face Landmarker's answers on them.
# Needs MediaPipe's Python wheel (1.3.0), OpenCV and NumPy; CI does not run it. See SOURCES.md.
# usage: GARIM_POSE_PBTXT=<geometry_pipeline_metadata_landmarks.pbtxt> \
#        python -I make_fixture.py <face_landmarker.task> <output directory>
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import render_synth as rs  # noqa: E402

W, H = 1280, 720

HEADER = """\
# Pose fixtures of garim-vision (src/pose/tests.rs and its benchmarks); made by make_fixture.py, see SOURCES.md.
# Numbers only: MediaPipe Face Landmarker 1.3.0 (Tasks, IMAGE mode, num_faces=1) run on synthetic renders
# of MediaPipe's canonical face mesh with a cartoon texture drawn in code. No photograph, no person.
# Per fixture:
#   fixture <id> <width> <height>
#   12 numbers: the top three rows of MediaPipe's facial transformation matrix, row-major
#   12 numbers: the top three rows of the applied pose [R | t] (rotation, translation in cm)
#   478 lines "x y z": MediaPipe's normalised landmarks (x / width, y / height, z scaled like x)
# Both matrices map the canonical model (cm) into the metric camera frame: x right, y up, z towards
# the viewer, a pinhole of 63 degrees vertical field of view.
# Angle convention of the tests: R = Ry(yaw) Rx(-pitch) Rz(roll); yaw > 0 turns the nose to the
# image's right, pitch > 0 lifts the chin, roll > 0 is counter-clockwise as displayed.
"""


def rot(yaw, pitch, roll):
    ry, rx, rz = (math.radians(a) for a in (yaw, -pitch, roll))
    Ry = np.array([[math.cos(ry), 0, math.sin(ry)], [0, 1, 0], [-math.sin(ry), 0, math.cos(ry)]])
    Rx = np.array([[1, 0, 0], [0, math.cos(rx), -math.sin(rx)], [0, math.sin(rx), math.cos(rx)]])
    Rz = np.array([[math.cos(rz), -math.sin(rz), 0], [math.sin(rz), math.cos(rz), 0], [0, 0, 1]])
    return Ry @ Rx @ Rz


def centred_poses():
    """Single axes -40..40 step 10, a 3x3x3 grid at +-30, 30 seeded random combinations within +-40, and
    8 off-centre / near / far placements (seed 4): 83 poses."""
    out = []
    t0 = (0.0, 0.0, -40.0)
    for ax in range(3):
        for a in range(-40, 41, 10):
            if a == 0 and ax > 0:
                continue
            ang = [0, 0, 0]; ang[ax] = a
            out.append(('axis', rot(*ang), t0))
    for y in (-30, 0, 30):
        for p in (-30, 0, 30):
            for r in (-30, 0, 30):
                if (y, p, r) != (0, 0, 0) and [y, p, r].count(0) < 2:
                    out.append(('grid', rot(y, p, r), t0))
    rng = np.random.default_rng(4)
    for _ in range(30):
        y, p, r = rng.uniform(-40, 40, 3).round(1)
        out.append(('random', rot(float(y), float(p), float(r)), t0))
    for _ in range(8):
        y, p, r = rng.uniform(-25, 25, 3).round(1)
        t = (round(float(rng.uniform(-12, 12)), 1), round(float(rng.uniform(-6, 6)), 1),
             round(float(rng.uniform(-70, -30)), 1))
        out.append(('offcentre', rot(float(y), float(p), float(r)), t))
    return [(f'{k}_{i:03d}', R, np.array(t)) for i, (k, R, t) in enumerate(out)]


def facing_rotation(t):
    """R (no roll) that turns the canonical's forward (+z) onto the direction from t back to the camera."""
    f = -t / np.linalg.norm(t)
    return rot(math.degrees(math.atan2(f[0], f[2])), math.degrees(math.asin(f[1])), 0.0)


def offaxis_poses():
    """The face 50 cm away on horizontal rays of +-20, +-30, +-35 degrees and vertical rays of 0, +-10,
    +-18 degrees, turned to look at the camera (30 rows); on the vertical ray 0 only, turned again by
    a yaw of +-30 or a pitch of +-15 (24 rows); then HARD_ROWS (5 rows)."""
    grid = [(h, v, rel) for h in (20, -20, 30, -30, 35, -35) for v in (0, 10, -10, 18, -18)
            for rel in ((0, 0), (30, 0), (-30, 0), (0, 15), (0, -15)) if rel == (0, 0) or v == 0]
    out = []
    for h, v, rel in grid + HARD_ROWS:
        t = np.array([50 * math.tan(math.radians(h)), 50 * math.tan(math.radians(v)), -50.0])
        R = facing_rotation(t) @ rot(rel[0], rel[1], 0)
        out.append((f'offaxis_h{h:+d}_v{v:+d}_yaw{rel[0]:+d}_pitch{rel[1]:+d}', R, t))
    return out


# The hardest turned rows of the full grid (horizontal rays 0, +-10, +-20, +-30, +-35; vertical rays 0,
# +-10, +-18; each turned by none, a yaw of +-30 or a pitch of +-15: 180 turned rows), measured with the
# refinement on MediaPipe's landmarks: the row with the largest refined error (8.74 degrees on its worst
# axis), and the only four on which the refined pose is further from the truth than MediaPipe's own.
HARD_ROWS = [
    (-35, -10, (-30, 0)),
    (0, 0, (30, 0)),
    (0, 0, (-30, 0)),
    (0, 0, (0, 15)),
    (0, 10, (0, 15)),
]


def landmarker(task):
    from mediapipe.tasks.python import BaseOptions
    from mediapipe.tasks.python.vision import FaceLandmarker, FaceLandmarkerOptions, RunningMode
    opts = FaceLandmarkerOptions(base_options=BaseOptions(model_asset_path=task),
                                 running_mode=RunningMode.IMAGE, num_faces=1,
                                 output_face_blendshapes=False,
                                 output_facial_transformation_matrixes=True)
    return FaceLandmarker.create_from_options(opts)


def f32(v):
    """The shortest decimal that reads back as the same f32."""
    return str(np.float32(v))


def write(path, lmk, poses):
    import mediapipe as mp
    with open(path, 'w', newline='\n') as out:
        out.write(HEADER)
        for name, R, t in poses:
            rgb, _ = rs.render(R, t, W, H)
            res = lmk.detect(mp.Image(image_format=mp.ImageFormat.SRGB, data=np.ascontiguousarray(rgb)))
            if not res.face_landmarks:
                sys.exit(f'no face found on {name}')
            m = np.array(res.facial_transformation_matrixes[0], np.float64)
            out.write(f'fixture {name} {W} {H}\n')
            out.write(' '.join(f32(v) for v in m[:3].ravel()) + '\n')
            applied = np.concatenate([R, t[:, None]], 1)
            out.write(' '.join(repr(float(v)) for v in applied.ravel()) + '\n')
            for p in res.face_landmarks[0]:
                out.write(f'{f32(p.x)} {f32(p.y)} {f32(p.z)}\n')
            print(name, flush=True)


if __name__ == '__main__':
    task, outdir = sys.argv[1], sys.argv[2]
    lmk = landmarker(task)
    write(os.path.join(outdir, 'face_pose_mediapipe.txt'), lmk, centred_poses())
    write(os.path.join(outdir, 'face_pose_offaxis.txt'), lmk, offaxis_poses())
