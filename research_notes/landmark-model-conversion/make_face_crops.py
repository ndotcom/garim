# SPDX-License-Identifier: GPL-3.0-or-later
"""Render the 83 synthetic face fixtures (MediaPipe's canonical face mesh drawn in code with a drawn
texture, 1280x720; no photograph, no person) and cut MediaPipe's tracking crop around MediaPipe's own
landmarks for each (bounds of the landmarks, rotation from point 33 to 263, squared, x1.5; bilinear,
zero border; /255) into one float32 array of shape [83, 256, 256, 3].

REF is the directory of the earlier scratch work that holds `reference/fixtures.json` (each fixture's
applied pose and MediaPipe 1.3.0's landmarks for it), `reference/scripts/render_synth.py` (the
renderer) and `scripts/facepose.py` (the crop). Those three are not in the repository; the renders
the landmark slice commits come with their own generator. Run with an interpreter that has numpy and
OpenCV:  python -B -I make_face_crops.py REF OUT.npz"""
import json, sys
import numpy as np

REF, OUT = sys.argv[1], sys.argv[2]
sys.path[:0] = [REF + '/reference/scripts', REF + '/scripts']
import render_synth as rs  # noqa: E402
import facepose as fp  # noqa: E402

fx = json.load(open(REF + '/reference/fixtures.json'))
fixtures = fx['fixtures'] if isinstance(fx, dict) else fx
xs, ids = [], []
for f in fixtures:
    W, H = f['image']['width'], f['image']['height']
    img, _ = rs.render(np.array(f['applied']['rotation']), np.array(f['applied']['translation_cm']), W, H)
    lm = np.array(f['mediapipe']['landmarks']) * [W, H, W]
    xs.append(fp.crop(img, fp.roi_from_landmarks(lm)).astype(np.float32) * (1.0 / 255.0))
    ids.append(f['id'])
np.savez(OUT, x=np.stack(xs), ids=np.array(ids))
print(len(xs), 'crops')
