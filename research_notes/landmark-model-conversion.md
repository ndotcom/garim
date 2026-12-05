# The face landmark model: Garim's conversion to ONNX, measured (2026-12-05)

Scope: the measurements behind `models/face_landmarks_detector/` and its
`MODEL_CARD.md` (ADR-0024). Made on 2026-12-05 on an Apple M1 (macOS 26,
arm64), in a scratch directory outside the repository; the same figures had
been measured on 2026-12-04 by an earlier conversion, which these repeat.
The scripts, the package list and the logs are in
`landmark-model-conversion/` beside this note. No picture of a real person
was used: the face inputs are drawings of MediaPipe's canonical face mesh
made in code with a drawn texture.

## Tools

- Python 3.12.13 in a virtual environment, packages exactly as in
  `landmark-model-conversion/pip-freeze.txt`: tensorflow 2.21.0, tf2onnx
  1.17.0, onnx 1.22.0, onnxruntime 1.31.0, numpy 2.5.5, protobuf 7.36.2.
- For the face crops and for reading the tflite's metadata, a second
  environment with mediapipe 1.3.0 and opencv-contrib-python 5.1.0.95
  (numpy 2.5.5).

## Source

| What | Bytes | SHA-256 |
| --- | --- | --- |
| `face_landmarker.task` from `https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task` | 3758596 | `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff` |
| its member `face_landmarks_detector.tflite` | 2553590 | `c7d54204ce0448474c7f3fa9af494787c0965cbdd6f20fc72867e43046bd43d5` |

The server's headers for the bundle on 2026-12-05: length 3758596, MD5
`b0e7274907a1644404fef66b28dd6d85` (equal to the file's), last modified
2023-05-03 18:02:21 GMT.

## Two conversions

The command, run twice from a directory holding `extract/` and `out/`:

```sh
python -B -I -m tf2onnx.convert --tflite extract/face_landmarks_detector.tflite \
    --output out/conv1.onnx --opset 18      # and out/conv2.onnx
```

Both exited 0; logs in `conv1.log` and `conv2.log` (the virtual
environment's path is shown as `<venv>`).

| Output | Bytes | SHA-256 | Canonical form's SHA-256 |
| --- | --- | --- | --- |
| `conv1.onnx` (committed as `face_landmarks_detector.onnx`) | 4921003 | `0325077da125fc520ce026c41769070ef99b79a261d538a34b4a6ab0e25e91b2` | `78315e1f1baca93d2853d8277ec6826b5b5bd1a4b4661fe26f8954ca0bfaa4d0` |
| `conv2.onnx` | 4921003 | `1ef31753fb4b206b49f3062c63932aa103608af7182b392525fe428a34ec56c1` | `78315e1f1baca93d2853d8277ec6826b5b5bd1a4b4661fe26f8954ca0bfaa4d0` |

The bytes differ (`cmp`: first at byte 925) because tf2onnx generates
initializer and symbolic-dimension names from a counter that changes
between runs. `canon.py` renames those by position; after it the two
files are byte-identical, and their hash equals the one the 2026-12-04
conversions gave. The graph's doc string records the input path
("converted from extract/face_landmarks_detector.tflite"), so the canonical
hash matches only when the member is read from that relative path.

`inspect_io.py` on the committed file: IR 8; opsets `ai.onnx` 18 and
`ai.onnx.ml` 2; producer "tf2onnx", version "1.17.0 None"; 223 nodes (Conv
106, PRelu 69, Add 34, MaxPool 6, Pad 3, Reshape 3, Transpose 1, Sigmoid
1); 257 initializers; 1199350 parameters. Input `input_12` float32
`[N, 256, 256, 3]`; outputs `Identity` float32 `[N, 1, 1, 1434]`,
`Identity_1` float32 `[N, 1, 1, 1]`, `Identity_2` float32 `[N, 1]`.

## What the outputs are

`output_meta.py` reads the tflite's own `TFLITE_METADATA` (model "Face mesh
detection model v2", version 1) and its output tensors:

| Index | tflite tensor | Metadata name | Metadata description |
| --- | --- | --- | --- |
| 0 | `Identity` | `face_landmarks` | "Undecoded face landmarks. Each landmark contains x, y, and z coordinates" |
| 1 | `Identity_1` | `presence` | "Prersence score of the face." (sic) |
| 2 | `Identity_2` | `tongue_out` | "Score of whether tongue is out of mouth." |

MediaPipe at commit `3a2602c8410c45c2f2563bf1a5718752d9e89615`
(`mediapipe/tasks/cc/vision/face_landmarker/face_landmarks_detector_graph.cc`):
two output tensors are used (line 92); they are split into [0, 1) and
[1, 2) (lines 123 to 131) as landmarks and presence (lines 293 to 294); the
presence goes through a sigmoid and a threshold (lines 309 to 324). Index 2
is not read.

## Parity with the tflite

`parity.py` runs the tflite (tensorflow 2.21.0's `tf.lite.Interpreter`,
default XNNPACK CPU delegate) and the ONNX file (ONNX Runtime 1.31.0, CPU,
one thread) on the same tensors: eight synthetic ones (zeros, ones, uniform
noise with seeds 0 to 4, a colour gradient) and 83 crops of synthetic face
renders made by `make_face_crops.py` (SHA-256 of the crop array
`d0dc177ab49dd194906500acd8dbcf808b01dbaeca3f0f0fa87afa45856d1609`, equal
on both days). The full table is `landmark-model-conversion/parity-conv1.md`;
units are pixels of the 256-pixel crop.

| Inputs | Largest point difference | Mean point difference | Largest presence-logit difference |
| --- | --- | --- | --- |
| 8 synthetic | 0.000519 (zeros) | 0.000105 | 9.82e-05 |
| 83 face renders | 0.000329 | 2.28e-05 | 3.91e-05 |

Zeros input: presence logit -14.11299 (TFLite) and -14.11309 (ONNX
Runtime). `conv2.onnx` gave the same ONNX Runtime outputs as `conv1.onnx`
on all 91 inputs.

## Presence and the third output (`output_ranges.py`)

| Inputs | Presence logit | After a sigmoid | Third output |
| --- | --- | --- | --- |
| 8 synthetic, no face | -15.58235 to -6.31811 | 0.000000 to 0.0018 | 0 to 0.991 |
| 83 face renders | 10.88074 to 22.48002 | 0.999981 to 1.000000 | 1.0e-05 to 0.231 |

## Depth sign (`depth_sign.py`)

On the 83 face renders: the nose tip's z (point 1) is -37.9 to -24.7 crop
pixels; the mean of points 234 and 454, beside the ears, is 47.6 to 77.0;
the mean z over all 478 points is -0.25 to 0.75. So z is relative to the
face's centre and smaller is closer to the camera, as Google's model card
says ("relative to the face center of mass", p. 1).

## Redoing it

1. Download and check the bundle; `unzip face_landmarker.task
   face_landmarks_detector.tflite -d extract`.
2. Convert twice (above); `canon.py IN OUT` on each, then `shasum -a 256`.
3. `make_face_crops.py REF crops.npz`, where REF holds the earlier scratch
   work's `fixtures.json`, renderer and `facepose.py`. The renderer is
   committed as `crates/garim-vision/tests/fixtures/pose/render_synth.py`
   (the same drawing code; the `.pbtxt` path comes from
   `GARIM_POSE_PBTXT`), and the 83 fixtures' poses and MediaPipe landmarks
   as `crates/garim-vision/tests/fixtures/pose/face_pose_mediapipe.txt`.
   Not committed: `facepose.py` (the crop around the landmarks) and a
   reader of that text file in place of `fixtures.json`. The landmark
   slice that commits Garim's synthetic renders re-measures these figures.
4. `parity.py model.tflite model.onnx crops.npz PREFIX`;
   `output_ranges.py PREFIX.json`; `depth_sign.py model.onnx crops.npz`;
   `output_meta.py model.tflite` (needs the mediapipe wheel);
   `inspect_io.py model.onnx`.

## Not measured

- Time per run and allocations (the 2026-12-04 measurement gave 5.2 to
  5.7 ms a run, one thread, on the M1 under load; not repeated).
- Any machine other than the M1; any x86 or Windows run.
- Parity with MediaPipe's whole pipeline (crop and projection): that is
  the landmark slice's test, against its own fixtures.
- Why tf2onnx's generated names change between runs (a fixed
  `PYTHONHASHSEED` did not stop it on 2026-12-04).
