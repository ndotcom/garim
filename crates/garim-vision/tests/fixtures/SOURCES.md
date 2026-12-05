# Test inputs of `garim-vision`: sources

The detector's tests make their frames in code (`tests/common/`). The
files below are the only test inputs read from disk. No photograph, and
no picture of a person, is used or stored: the pose fixtures hold numbers
only.

| File | Made by | What it is |
| --- | --- | --- |
| `pose/face_pose_mediapipe.txt` | `pose/make_fixture.py` | 83 renders of the canonical face 40 cm in front of the camera (single axes from -40 to 40 degrees in steps of 10, a grid at plus and minus 30, 30 seeded random poses within 40 degrees) and 8 off-centre ones 31 to 64 cm away; 1280x720 |
| `pose/face_pose_offaxis.txt` | `pose/make_fixture.py` | 59 renders of the canonical face 50 cm away, 1280x720. A grid of 54: 30 on horizontal rays of plus and minus 20, 30 and 35 degrees and vertical rays of 0, plus and minus 10 and 18 degrees, turned to look at the camera; and the 24 rows of the vertical ray 0 turned again by a yaw of plus or minus 30 or a pitch of plus or minus 15 degrees. Then the five hardest turned rows of the full turned grid (horizontal rays 0 to 35 degrees, 180 rows), named in `make_fixture.py` (`HARD_ROWS`): the row with the largest refined error (8.74 degrees on its worst axis) and the only four on which the refined pose is further from the truth than MediaPipe's own. Medians on all 59 rows, against the applied pose: mouth 0.028 refined against 0.176 unrefined, chin 0.066 against 0.161 of the inter-ocular distance |

Each fixture holds MediaPipe's facial transformation matrix (its top three
rows), the pose the face was rendered at, and MediaPipe's 478 normalised
landmarks; the files' headers state the format and the conventions. The
angle convention of the tests is R = Ry(yaw) Rx(-pitch) Rz(roll) in
MediaPipe's metric camera frame (x right, y up, z towards the viewer):
yaw > 0 turns the nose to the picture's right, pitch > 0 lifts the chin,
roll > 0 is counter-clockwise as displayed.

## How they were made

- The pictures: `pose/render_synth.py` draws MediaPipe's canonical face
  mesh (468 vertices, 898 triangles and their texture coordinates from
  `geometry_pipeline_metadata_landmarks.pbtxt` of
  https://github.com/google-ai-edge/mediapipe @
  dd1d0716a979cc3c94803df6c65c0cde3c53726e, Apache-2.0) with a cartoon
  texture drawn in code (skin, eyes, irises, brows, lips, nostrils),
  smooth shading and a z-buffer, through a pinhole camera of 63 degrees
  vertical field of view. The pictures exist only in memory while the
  script runs; none is stored.
- The numbers: MediaPipe Face Landmarker from the Python package
  `mediapipe` 1.3.0 (Tasks API, IMAGE mode, one face, blendshapes off,
  transformation matrices on), with the model file `face_landmarker.task`
  (float16, version 1) from
  https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task,
  SHA-256
  `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff`.
  Each number is written as the shortest decimal that reads back as the
  same `f32`.
- To make them again (needs MediaPipe's wheel, OpenCV and NumPy; CI does
  not run this): `GARIM_POSE_PBTXT=<the .pbtxt> python -I
  pose/make_fixture.py <face_landmarker.task> <output directory>`. Run on
  2026-12-05 with Python 3.12.13, numpy 2.5.5 and opencv-contrib-python
  5.1.0.95 on an Apple M1 (macOS 26.6.2); the 83 centred rows came out
  identical, number for number, to an earlier run of the same renders.
- SHA-256, with LF line endings (kept by `.gitattributes`):
  `face_pose_mediapipe.txt`
  `cc58e7cbeccfc8e6410cc053f00c51a57648ac0b82fc7640147098ad33bfb859`;
  `face_pose_offaxis.txt`
  `9fdb17ef12e5af6d93e8a2c805bba12b0d33c1aa743baad86a223becf9538ffe`. Both
  files are exactly what `make_fixture.py` as committed writes: it was run
  again on 2026-12-05 and its output compared byte for byte. The tests
  read the files with `str::lines`; no test checks the hash.
- The pinned results of `refinement_matches_the_float32_reference_on_the_fixtures`
  (`src/pose/tests.rs`, `PINNED`) were made on 2026-12-05 by
  `pose/refine_reference.py`: an independent float32 implementation of the
  same refinement (MediaPipe's 33 weighted points, undamped, three steps,
  the scale kept), Garim's own code, not run by the tests. It was started
  from MediaPipe's matrix in the fixture, on the rows `axis_006`,
  `offcentre_075`, `offaxis_h+30_v+10_yaw+0_pitch+0`,
  `offaxis_h-35_v-18_yaw+0_pitch+0`, `offaxis_h+35_v+0_yaw+30_pitch+0` and
  `offaxis_h-20_v+0_yaw+0_pitch-15`. It needs NumPy, the two fixture files
  and MediaPipe's `geometry_pipeline_metadata_landmarks.pbtxt` (the commit
  above) for the 33 ids, weights and vertices:
  `python -I pose/refine_reference.py <the .pbtxt>`.

The numbers are outputs of MediaPipe (Apache-2.0 program and model) on
renders of MediaPipe's canonical face mesh (Apache-2.0 data). Upstream has
no NOTICE file. They are attributed in `THIRD_PARTY.md` like the data they
derive from.
