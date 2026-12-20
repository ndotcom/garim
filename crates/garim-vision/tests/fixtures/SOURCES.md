# Test inputs of `garim-vision`: sources

The detector's tests make their frames in code (`tests/common/`). The
files below are the only test inputs read from disk. No photograph, and
no picture of a person, is used or stored: the pose fixtures hold numbers
only, and the landmark fixtures hold drawings of MediaPipe's canonical
face mesh made in code (see "Landmark fixtures" below).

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

## Landmark fixtures

`landmarks/` holds thirteen fixtures of `tests/landmark_parity.rs`, each
a picture `<name>.png` (1280x720, 8-bit RGB) and a text file `<name>.txt`:
the crop the generator computed (centre, width and height in frame
pixels, with pixel k's centre at k; the rotation in radians, positive
clockwise on the screen) and MediaPipe's 478 landmarks for it, normalised
(x / width, y / height, z scaled like x). Each file's header states the
format. The pictures are drawings: `pose/render_synth.py` draws
MediaPipe's canonical face mesh with a cartoon texture made in code, as
for the pose fixtures above. No photograph, no person.

| Name | The face (yaw, pitch, roll in degrees, the angle convention above; 40 cm from the camera unless stated) |
| --- | --- |
| `frontal` | 0, 0, 0 |
| `yaw_p40`, `yaw_m40` | yaw +40, -40 |
| `pitch_p30`, `pitch_m30` | pitch +30, -30 |
| `roll_p45`, `roll_m45` | roll +45, -45 |
| `mixed_a`, `mixed_b`, `mixed_c` | (25, -15, 10), (-30, 20, -20), (15, 25, 30) |
| `leaving_right_10` | (10, 0, 0), moved right until 10 % of the face's width lies beyond the frame |
| `leaving_top_20` | (0, -10, 5), moved up until 20 % of its height lies beyond the frame |
| `leaving_bottom_30` | (-15, 0, -10), moved down until 30 % of its height lies beyond the frame |

The pictures are committed because they cannot be redrawn at test time
(OpenCV's anti-aliased fills and blur); the generator is committed
beside them and CI does not run it.

### How they were made

- `landmarks/make_fixtures.py` renders each face with
  `pose/render_synth.py` (the mesh file
  `geometry_pipeline_metadata_landmarks.pbtxt` of
  https://github.com/google-ai-edge/mediapipe @
  3a2602c8410c45c2f2563bf1a5718752d9e89615, identical to the file at
  dd1d0716a979cc3c94803df6c65c0cde3c53726e that the pose fixtures used),
  writes the picture with OpenCV (PNG, compression 9), and runs MediaPipe
  Face Landmarker from the Python package `mediapipe` 1.3.0 (Tasks API,
  VIDEO mode, one face, blendshapes and matrices off; the same
  `face_landmarker.task` as above, SHA-256
  `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff`) on
  the same picture five times.
- The crop is computed from the fourth frame's output landmarks by
  MediaPipe's own rule for the next frame's rectangle
  (`mediapipe/tasks/cc/vision/face_landmarker/face_landmarks_detector_graph.cc`
  @ 3a2602c8, lines 140-156 and 339-371: the bounds of all 478 points, the
  rotation from point 33 to point 263, the long side squared in pixels,
  times 1.5); the reference is the fifth frame's output.
- MediaPipe builds its next crop from its raw landmarks and smooths only
  its output (`face_landmarker_graph.cc`, lines 462-467), with a One Euro
  filter whose weight on a new value is about 0.01 for a still face at 30
  frames a second. Fed 33 ms apart, the output still lagged the model's by
  up to a pixel after five frames (0.1 px on average even after forty). So
  the five frames are fed 10,000 s apart (timestamps 0, 10^7, 2 x 10^7 ...
  ms): the filter's weight on a new value is then above 0.9996, and each
  output is, to a few hundredths of a pixel, the model's own on the crop
  taken from the frame before. Because the crop is built here from the
  fourth OUTPUT rather than from MediaPipe's raw fourth landmarks, it is
  close to, not identical with, the one MediaPipe used; the comparison
  holds because the output in frame pixels changes little under such a
  shift. Measured on these crops with OpenCV's own `warpPerspective` (as
  MediaPipe calls it) and ONNX Runtime 1.31.0 in place of MediaPipe's run:
  fixture means 0.010 to 0.040 px, 0.234 px at most (a check in scratch,
  not committed).
- Each number is written as the shortest decimal that reads back as the
  same `f32`.
- To make them again (needs MediaPipe's wheel, OpenCV and NumPy; CI does
  not run this): `GARIM_POSE_PBTXT=<the .pbtxt> python -I
  landmarks/make_fixtures.py <face_landmarker.task> <output directory>`.
  Run on 2026-12-05 with Python 3.12.13, numpy 2.5.5,
  opencv-contrib-python 5.1.0.95 and mediapipe 1.3.0 on an Apple M1
  (macOS 26.6.2); a second run the same day wrote all 26 files byte for
  byte the same.
- Sizes: the thirteen pictures 554,378 bytes together (36 to 52 KB each);
  the text files about 16.6 KB each.
- SHA-256 (the `.txt` files with LF line endings, kept by
  `.gitattributes`; the tests read them with `str::lines` and check no
  hash):

| File | SHA-256 |
| --- | --- |
| `frontal.png` | `e031d4e00caed89573ac64c08493bad6af1fa8ef724522e6b99b6c2dfac523e0` |
| `frontal.txt` | `e70a60eca88bdb7520854f854026dd239fc120ef6d8f62a13d59560042cf3dae` |
| `yaw_p40.png` | `a589ee06015c48c9c501e89ea11ae338966071f6ac8c8eb928527b515ac0a0dd` |
| `yaw_p40.txt` | `4582d1f5c39fb7f692480a933301420f0d7f0c2cc048c4f640a90440e753bf58` |
| `yaw_m40.png` | `5de74509a2b46d7376eff866badef66c10ac6e4c967dd9440c8d0e5657f84680` |
| `yaw_m40.txt` | `e57275baa59a32069cfea3006542daa7400e5f472f3188f1329c3e098a1ae8a0` |
| `pitch_p30.png` | `0c5ce2cd54511367cac837ec2fb0390a93b89087ff91ea9c8da549c03d6119c1` |
| `pitch_p30.txt` | `96a33ffa6f88dd0ecd7a03aa360927f5deeab13fa1656a23be1f07e5d50a8d96` |
| `pitch_m30.png` | `b26d4bbf516f6edc5fba24a505fc834caea56459bf4be3ad168dd2bbf6630951` |
| `pitch_m30.txt` | `e2bd171b57d544a7e2f2c5c83ea187cd9eacd84306d89604d3685c3e61f172a6` |
| `roll_p45.png` | `6565a0ebaa295c2c8162ccdfdd6fc87f7aa89ae90498e1794e391f3028a4e36f` |
| `roll_p45.txt` | `8f1d36bb4bd926434ac5f511dcf2da63e49a073263d1daf628bd840dc4db0a8d` |
| `roll_m45.png` | `242531c7dd317721328ec762f2f992b24080fdc390a17acdb8ed88249ca7a337` |
| `roll_m45.txt` | `0b3f64b2795fd2b4c0014673f1e1210dedd72560b980b7c6715328f61011271f` |
| `mixed_a.png` | `aba7accdcc4ab6d01efa1dc51231a437db340ce1245d3909496c70f4bcfbb5af` |
| `mixed_a.txt` | `d8d506a4fc3ba6202d56de3a7e43b9c7f752f26475ae206c0759d97b67f74c30` |
| `mixed_b.png` | `a542e3f91c8e21ef5f5ce9e2af6630898e82a05b0a19f283955fa30357d3e735` |
| `mixed_b.txt` | `dc8c8d4c636c0d9f3fbd31d860d2c5098b9a7622a02ceac48a1f70ecd6f997e6` |
| `mixed_c.png` | `0984dbe41bdefcac415921a933a3b98802904fa4544f80570b38bb626bc50a55` |
| `mixed_c.txt` | `aa1d8eb72bbc72bfaf3aae678f3dc2d3c278a940c2790b40ceb8cb57740715d2` |
| `leaving_right_10.png` | `8530d0f41ee086239343e719ce5a5a0cc2bba448f2217c2d8dea4448a9887d0d` |
| `leaving_right_10.txt` | `047ad42af93ec6fb0657af5f254d091ab6201a4907139ad0a0c158f91ae58ceb` |
| `leaving_top_20.png` | `fcf25653672bfd84d64d426473f1aa820cd61589d7ba2a09dad04727bbb89ceb` |
| `leaving_top_20.txt` | `f6051cc897ec0a2e9c9a7f88028c80fb7489f229d91d93591f56e223bcc67427` |
| `leaving_bottom_30.png` | `c24bf784cc0a7ce9d23247f41a4395b7e2a7ab9ecd9a38c6601ba445bdb06f96` |
| `leaving_bottom_30.txt` | `0b04f3077f33d1ce2bf97df853f7f6f00cc7bea2affe2168b9fa6c1964facabb` |

### The parity test's tolerances

Each is three times the figure measured on an Apple M1 when the landmark
crop was designed, on the design's scratch renders: 0.168 px per point in
x and y (limit 0.504), 0.022 px for a fixture's mean in x and y (limit
0.066), 0.99 px per point in z (limit 2.97); and the presence logit must
be above 4.6 (a probability of 0.99). On the committed fixtures the same
Apple M1 measures, with Garim's crop and ONNX Runtime 1.31.0
(2026-12-05): 0.225 px per point at most (`leaving_right_10`), fixture
means 0.012 to 0.044 px, 0.86 px in z at most, logits 6.83 to 20.96. The
limits were kept as designed, the tighter choice.

The rule for changing a limit: a limit changes only if the test fails
it on a CI platform. Then the failing figures are quoted in the pull
request that changes it, the cause of the failure is looked for first,
and the new limit is at most 1.5 times the largest figure measured on any
CI platform. Until a platform fails, nothing changes; a limit is never
changed to make a port pass.

The numbers are outputs of MediaPipe (Apache-2.0 program and model) on
renders of MediaPipe's canonical face mesh (Apache-2.0 data). Upstream has
no NOTICE file. They are attributed in `THIRD_PARTY.md`.

## The synthetic matte model (`tests/matte_hook.rs`, `MATTE_FIXTURE`)

A 182-byte ONNX model with exactly the person matte's input and output
names and shapes (`input_1` f32 `[1, 144, 256, 3]`, `segment_back` f32
`[1, 144, 256, 1]`): one `Slice` node that keeps channel 0 of the input,
so it returns the input's red channel. It has no weights; its three
`int64` constants are the slice's start (0), end (1) and axis (3). It is
not a model of anything and is not bundled (nothing under `models/`).
Garim's own work, made on 2026-12-10, under the repository's licence
(GPL-3.0-or-later).

Its bytes are a constant in the test, with no copy on disk: a constant is
not changed by a checkout's line endings, so there is no file to keep
equal to it.

Made with Python 3.15.0 and the package `onnx` 1.23.2 (with `protobuf`
7.37.0), opset 18 (the default domain), IR version 8, by these lines, run
twice with byte-identical output:

```python
from onnx import TensorProto, helper as h
import onnx
c = lambda n, v: h.make_tensor(n, TensorProto.INT64, [1], [v])
graph = h.make_graph(
    [h.make_node("Slice", ["input_1", "s", "e", "a"], ["segment_back"])],
    "matte_fixture",
    [h.make_tensor_value_info("input_1", TensorProto.FLOAT, [1, 144, 256, 3])],
    [h.make_tensor_value_info("segment_back", TensorProto.FLOAT, [1, 144, 256, 1])],
    [c("s", 0), c("e", 1), c("a", 3)])
model = h.make_model(graph, opset_imports=[h.make_opsetid("", 18)], ir_version=8)
onnx.checker.check_model(model, full_check=True)
data = model.SerializeToString()
```

SHA-256 of the bytes, as provenance only (no test checks it; the tests
check that the model loads and returns the red channel):
`2ac25146acfeb385033c48215d0c693c2f0a2e031c9317733566fa8441fa2ca2`.

## The synthetic multiclass model (`tests/matte_hook/multiclass.rs`, `MULTICLASS_FIXTURE`)

A 160-byte ONNX model with exactly the multiclass segmenter's input and
output names and shapes (`input_29` f32 `[1, 256, 256, 3]`, `Identity` f32
`[1, 256, 256, 6]`): one `Concat` node of the input with itself on axis 3,
so the six logits of a pixel are its R, G, B, R, G, B, known values for
the person-weight test. It has no weights and no constants. It is not a
model of anything and is not bundled (nothing under `models/`). Garim's
own work, made on 2026-12-14, under the repository's licence
(GPL-3.0-or-later).

Its bytes are a constant in the test, with no copy on disk, as the matte
fixture's are. Unlike that fixture it was not written by Python: it was
encoded by hand in protobuf's wire format (ModelProto: `ir_version` 8, the
graph, `opset_import` of the default domain at 18; one NodeProto with the
two inputs, the output, `op_type` `Concat` and the INT attribute `axis` 3;
the graph's name `multiclass_fixture`; the input's and the output's
ValueInfoProto with element type FLOAT and the four fixed dimensions),
meant to equal what the package `onnx` would write for these lines (not
checked; the tests run the model and check its output):

```python
from onnx import TensorProto, helper as h
graph = h.make_graph(
    [h.make_node("Concat", ["input_29", "input_29"], ["Identity"], axis=3)],
    "multiclass_fixture",
    [h.make_tensor_value_info("input_29", TensorProto.FLOAT, [1, 256, 256, 3])],
    [h.make_tensor_value_info("Identity", TensorProto.FLOAT, [1, 256, 256, 6])])
model = h.make_model(graph, opset_imports=[h.make_opsetid("", 18)], ir_version=8)
```

That the bytes are this model is shown by the tests, not by a comparison
with Python's output: ONNX Runtime loads them, reports the names and
shapes the segmenter checks, and returns the input twice
(`the_fixture_multiclass_model_gives_the_expected_weights`). The refusal
test changes single bytes of the constant (the output's channel count, and
the input's and the output's height) to make models of other shapes; each
change is checked against the byte it replaces.

SHA-256 of the bytes, as provenance only (no test checks it):
`95fbbd034abec1a7aee05f154cf6ab4a4e812af7d129ad576c4a910a299d883a`.

## The synthetic scaled multiclass models (`tests/coreml_session.rs`, `scaled_fixture`)

A family of small ONNX models with the multiclass segmenter's input and
output names and shapes (`input_29` f32 `[1, 256, 256, 3]`, `Identity` f32
`[1, 256, 256, 6]`) and ONE weight: a scalar f32 initializer `c`. The
graph has two nodes: `Mul(input_29, c)` into `scaled`, then
`Concat(input_29, scaled)` on axis 3 into `Identity`, so the six logits of
a pixel are its R, G, B and then R, G, B times `c`. Two of these models
with different `c` differ in their weight only, with the same tensor
names: the case in which ONNX Runtime's CoreML cache, keyed by those names,
would run one model's compiled form for the other (ADR-0028, amendment of
2026-12-14). The tests use `c` = 1 and `c` = -2. It is not a model of
anything and is not bundled. Garim's own work, made on 2026-12-14, under
the repository's licence (GPL-3.0-or-later).

The bytes are not stored at all, neither as a constant nor on disk: the
test builds them in code each time with a small writer of protobuf's wire
format (ModelProto: `ir_version` 8, the graph, `opset_import` of the
default domain at 18; GraphProto: the two NodeProtos, the name
`multiclass_scaled_fixture`, the initializer, and the input's and the
output's ValueInfoProto with element type FLOAT and the four fixed
dimensions; the `Concat` node carries the INT attribute `axis` 3; the
initializer is a TensorProto of data type FLOAT, no dimensions, one value
in `float_data`, named `c`). That the bytes are this graph is shown by
`the_scaled_fixture_runs_on_the_cpu_as_described`, which runs each model on
ONNX Runtime's CPU provider and checks every weight against the formula;
whether CoreML builds these graphs is not known in advance, and the CoreML
test says so and is skipped where it does not.
