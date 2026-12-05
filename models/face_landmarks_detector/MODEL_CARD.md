# Face landmarks detector (Google's Face Landmarker, converted to ONNX by Garim)

## What it is

The landmark network of Google's MediaPipe Face Landmarker ("Face Mesh
V2"). Given a crop of the picture around one face, it gives 478 points on
the face's surface, each with a depth, and one number that says how likely
it is that a face fills the crop (the presence logit).

Garim uses it to know where a face's surface is and how the head is turned,
so that a mask can be drawn on the face (ADR-0024). Its outputs are
positions on one frame. Garim never uses them to tell faces apart or to
recognise anyone. They live only in per-frame buffers and are never
written to disk, logged or sent. `.claude/rules/privacy-invariants.md`
names the only state kept across frames. The landmark stage's (ADR-0024):
per face that is given landmarks, at most two faces, the crop's centre,
size and rotation, the smoothing filter's state for the 478 points, and
one on/off bit; bounded, reset when the face has no landmarks in a frame
and on a new capture generation, freed with the track, never logged,
written, compared with anything or matched across faces or time. And the
artwork filter's (ADR-0015): per track, the smoothed centre, size and
eye-line vector, in a table of bounded size that is cleared on a new
capture generation, freed when the track leaves, and never logged or
written. Google's own card
says the landmarks provide no recognition (see "Google's model card"
below).

## Files

| File | Bytes | SHA-256 |
| --- | --- | --- |
| `face_landmarks_detector.onnx` | 4921003 | `0325077da125fc520ce026c41769070ef99b79a261d538a34b4a6ab0e25e91b2` |

This file is **modified**: converted from TFLite to ONNX by Garim (Apache
License 2.0, section 4(b)). The conversion changes the file format only:
the computation and its weights are those of Google's file (tf2onnx
translated and simplified the operations) (the
float16 weights are stored as float32; see "Parity" below for how closely
the outputs agree).

## Where it comes from

Google's Face Landmarker task bundle, float16, version 1:

- URL:
  <https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task>
- 3758596 bytes, SHA-256
  `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff`
  (MD5 `b0e7274907a1644404fef66b28dd6d85`, which equals the MD5 the server
  reports for the object; last modified 2023-05-03 18:02:21 UTC; checked
  2026-12-05).

The bundle is a zip archive with four members. Garim takes one:

| Member | Bytes | SHA-256 | In Garim |
| --- | --- | --- | --- |
| `face_landmarks_detector.tflite` | 2553590 | `c7d54204ce0448474c7f3fa9af494787c0965cbdd6f20fc72867e43046bd43d5` | converted, this directory |
| `face_detector.tflite` | 229746 | | not shipped, not used (Garim's detector is YuNet, ADR-0006) |
| `face_blendshapes.tflite` | 955312 | | not shipped, not used (Garim infers no expression) |
| `geometry_pipeline_metadata_landmarks.binarypb` | 19376 | | not shipped (the pose solver's constants are taken from MediaPipe's source, ADR-0024) |

What Google's file says of itself (its `TFLITE_METADATA` buffer, schema
identifier `M001`, read on 2026-12-05 from the file with the hash above by
parsing the buffer's `ModelMetadata` table): name "Face mesh detection
model v2", description "Detects 478 face landmarks", version "1"
(min_parser_version "1.0.0"), author "MediaPipe"; its `license` and
`associated_files` fields are absent. The file holds no licence text, no
copyright line and no other notice (no string in it contains "licen",
"copyright" or "Apache"). The conversion does not carry this buffer into
the ONNX file; the author's name is kept here and in `THIRD_PARTY.md`.

## How the file was made

In a directory holding the bundle, with Python 3.12.13 and exactly these
packages: tensorflow 2.21.0, tf2onnx 1.17.0, onnx 1.22.0 (and, resolved by
pip with them: numpy 2.5.5, protobuf 7.36.2, flatbuffers 25.12.19, keras
3.16.0, ml_dtypes 0.7.0; onnxruntime 1.31.0 for the checks below), on macOS
arm64:

```sh
curl -fLO https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task
shasum -a 256 face_landmarker.task
# 64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff  face_landmarker.task
mkdir extract out
unzip face_landmarker.task face_landmarks_detector.tflite -d extract
python -B -I -m tf2onnx.convert --tflite extract/face_landmarks_detector.tflite \
    --output out/conv1.onnx --opset 18
```

`out/conv1.onnx` was then copied unchanged to this directory as
`face_landmarks_detector.onnx`.

The member's relative path matters: tf2onnx writes
"converted from extract/face_landmarks_detector.tflite" into the graph's
doc string, and that string is part of the canonical form below. No custom
operator, no extra flag; tf2onnx's optimizer ran with its defaults and
reported "Cast -252 (252->0), Const -35 (292->257), Identity -3 (3->0),
Reshape -32 (35->3), Transpose -435 (436->1)".

### Reproducibility

Two conversions give the same graph and bitwise equal weights but
different bytes (generated initializer names); reproducibility is claimed
for the canonical form, checked by hand.

The canonical form is the ONNX file after the script below, run with the
same `onnx` 1.22.0: it renames every initializer to `w<k>` in order of
first use by the nodes, every node to `n<k>` and every inner tensor to
`t<k>.<j>` by position, and every symbolic dimension to `d<k>` in order,
keeping the graph's input and output names, and saves the result. Its
SHA-256 is

`78315e1f1baca93d2853d8277ec6826b5b5bd1a4b4661fe26f8954ca0bfaa4d0`

for the committed file and for every conversion made so far (two on
2026-12-04, two more on 2026-12-05; the committed file is the first of the
2026-12-05 pair; the second had SHA-256
`1ef31753fb4b206b49f3062c63932aa103608af7182b392525fe428a34ec56c1`).

```python
import sys, onnx

m = onnx.load(sys.argv[1]); g = m.graph
keep = {v.name for v in g.input} | {v.name for v in g.output}
ren = {}
inits = {t.name: t for t in g.initializer}
order = []
for n in g.node:
    for i in n.input:
        if i in inits and i not in ren:
            ren[i] = f"w{len(order)}"; order.append(inits[i])
for k, n in enumerate(g.node):
    n.name = f"n{k}"
    for j, o in enumerate(n.output):
        if o not in keep: ren[o] = f"t{k}.{j}"
for n in g.node:
    n.input[:] = [ren.get(i, i) for i in n.input]
    n.output[:] = [ren.get(o, o) for o in n.output]
for t in order: t.name = ren[t.name]
del g.initializer[:]; g.initializer.extend(order)
dims = {}
for v in list(g.input) + list(g.output):
    for d in v.type.tensor_type.shape.dim:
        if d.dim_param:
            d.dim_param = dims.setdefault(d.dim_param, f"d{len(dims)}")
onnx.save(m, sys.argv[2])
```

(`python -I canon.py face_landmarks_detector.onnx canonical.onnx`, then
`shasum -a 256 canonical.onnx`.)

## Input and output

The file: ONNX IR version 8, opsets `ai.onnx` 18 and `ai.onnx.ml` 2,
producer name "tf2onnx" with version string "1.17.0 None", 223 nodes, 257
initializers, 1199350 parameters.

| Name | Element type | Shape | Meaning |
| --- | --- | --- | --- |
| input `input_12` | float32 | `[N, 256, 256, 3]` | the crop, RGB, values in [0, 1], rows top to bottom (NHWC) |
| output `Identity` | float32 | `[N, 1, 1, 1434]` | 478 points, each `x, y, z` in that order |
| output `Identity_1` | float32 | `[N, 1, 1, 1]` | the presence logit |
| output `Identity_2` | float32 | `[N, 1]` | a third score (the tflite's metadata: "tongue_out"); Garim does not read it |

`N` is a symbolic batch dimension; Garim runs one crop at a time (N = 1).

What each output is comes from the tflite file's own metadata
(`TFLITE_METADATA`, model "Face mesh detection model v2", version 1). It
describes the three outputs in this order, which is also the order of the
tflite's output tensors `Identity`, `Identity_1`, `Identity_2` and of the
ONNX file's outputs of the same names: `face_landmarks`, "Undecoded face
landmarks. Each landmark contains x, y, and z coordinates";
`presence`, "Prersence score of the face." (sic); `tongue_out`, "Score of
whether tongue is out of mouth." MediaPipe's graph splits the model's
outputs into the ranges [0, 1) and [1, 2) and takes the landmarks from the
first and the presence from the second, to which it applies a sigmoid and
a threshold
(`mediapipe/tasks/cc/vision/face_landmarker/face_landmarks_detector_graph.cc`
lines 92, 123 to 131, 293 to 294 and 309 to 324); it does not read index 2,
and neither does Garim. Measured with ONNX Runtime 1.31.0: after a
sigmoid, `Identity_1` is 0.999981 to 1.000000 on 83 synthetic face renders
and 0.000000 to 0.0018 on 8 inputs with no face (zeros, ones, noise, a
gradient); `Identity_2` lies between 0 and 0.991 on all 91 inputs (in the
graph it is the output of a Sigmoid node, reshaped).

The measurements behind this card, with the scripts to redo them, are in
`research_notes/landmark-model-conversion.md`.

- **x and y** are in pixels of the 256 x 256 crop. MediaPipe divides them
  by 256 and maps the crop back into the picture
  (`mediapipe/calculators/tensor/tensors_to_landmarks_calculator.cc`
  lines 150 to 196, `mediapipe/calculators/util/landmark_projection_calculator.cc`
  lines 103 to 127).
- **z (depth)** is on the same scale as x (crop pixels), relative to the
  face's centre: smaller is closer to the camera. Measured on 83 synthetic
  renders: the nose tip's z is between -37.9 and -24.7, the points beside
  the ears are between 47.6 and 77.0, and the mean over the 478 points is
  between -0.25 and 0.75. Google's card: "z-coordinates are relative to the
  face center of mass and are scaled proportionally to the face width"
  (p. 1). MediaPipe divides z by 256 like x and then multiplies it by the
  length, in picture pixels, of the crop's unit x-axis mapped into the
  picture (`CalculateZScale`, `landmark_projection_calculator.cc` lines 53
  to 66, applied at lines 120 to 126); on a picture that is not square that
  factor depends on the crop's rotation.
- **The presence logit** is the model's raw output, before a sigmoid.
  MediaPipe applies a sigmoid and compares the result with a threshold
  (`mediapipe/tasks/cc/vision/face_landmarker/face_landmarks_detector_graph.cc`
  lines 309 to 324); a probability of 0.5 is a logit of 0. An all-zeros
  input gives -14.11309 in ONNX Runtime 1.31.0 (-14.11299 in TFLite).

MediaPipe's source is cited at commit
`3a2602c8410c45c2f2563bf1a5718752d9e89615` of
<https://github.com/google-ai-edge/mediapipe>.

## Parity with Google's file

The committed file and Google's member were run on the same input tensors:
TFLite through `tf.lite.Interpreter` of tensorflow 2.21.0 (its default CPU
delegate, XNNPACK) and ONNX Runtime 1.31.0 (CPU, one thread). Inputs: eight
synthetic tensors (all zeros, all ones, uniform noise with seeds 0 to 4, a
colour gradient) and 83 crops of synthetic face renders (MediaPipe's
canonical face mesh drawn in code with a drawn texture, 1280 x 720, no
photograph; cropped around MediaPipe's own landmarks for each render).

| Inputs | Largest point difference | Mean point difference | Largest presence-logit difference |
| --- | --- | --- | --- |
| 8 synthetic | 0.000519 crop px (zeros) | 0.000105 crop px | 9.82e-05 |
| 83 face renders | 0.000329 crop px | 2.28e-05 crop px | 3.91e-05 |

That is float32 rounding between two runtimes.

The figures on the 83 face renders cannot yet be redone from the
repository alone. The renderer is committed
(`crates/garim-vision/tests/fixtures/pose/render_synth.py`, the same
drawing code with only the path of MediaPipe's `.pbtxt` read from an
environment variable), and so are the 83 fixtures' applied poses and
MediaPipe's landmarks for them
(`crates/garim-vision/tests/fixtures/pose/face_pose_mediapipe.txt`). Still
missing are the crop around the landmarks (`facepose.py` of the earlier
scratch work) and a reader of that text file; see
`research_notes/landmark-model-conversion.md`, "Redoing it", step 3. The
landmark slice that commits Garim's synthetic renders re-measures them. The two 2026-12-05
conversions gave identical ONNX Runtime outputs on all 91 inputs.
Measured on an Apple M1, 2026-12-05; the same figures were measured on the
2026-12-04 conversions.

## Google's model card

"Model Card MediaPipe Face Mesh V2",
<https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf>
(7 pages, 3476420 bytes, SHA-256
`c6add060f4ebfb37b2690136b6c711c7e5fcb7038baa2649ae3338b83979565a`; model
date September 15, 2022; authors Geng Yan and Ivan Grishchenko, Google;
read 2026-12-05). Page numbers below are the card's.

What it says:

- Licence: "Apache License, Version 2.0" (p. 1).
- Input: a face cropped "with 25% margin on each side, and resized to
  256x256" (p. 1). Output: 478 3D landmarks and a face flag whose
  probability threshold "is set at 0.5 by default" (p. 1).
- Intended use: facial surface landmarks from video of front-facing
  smartphone cameras, primarily for AR entertainment (p. 2). Out of scope:
  life-critical decisions, and "Predicted face landmarks do not provide
  facial recognition or identification and do not store any unique face
  representation." (p. 2)
- Limits: meant for tracking mode, where the crop is accurate; not suitable
  for faces turned more than 80 degrees from the camera, tilted more than
  8 degrees from vertical, less than half visible, or too far away;
  quality degrades with bad light, noise, motion and overlapping faces
  (pp. 2 to 3). Page 2 names a model input of 192x192 while page 1 and the
  file use 256x256; the card does not explain this.
- Fairness: errors over 17 geographic subregions, perceived gender and
  Fitzpatrick skin types 1 to 6, each within the card's own fairness goal
  (pp. 5 to 7).

What it does not say: it names no training dataset and no terms for the
training data. It says the images were captured on many smartphone
cameras, front and back, in real-world conditions "via an AR (Augmented
Reality) application" (p. 3), and that its evaluation samples are "from the
same source as training samples" (p. 5). So the training data is Google's
own collection, with terms not stated. The weights are published by Google
under Apache-2.0; this is recorded as ADR-0006 recorded what is known of
YuNet's training data. This is not legal advice.

## Licence

Apache License 2.0. `LICENSE` in this directory is the root `LICENSE` file
of <https://github.com/google-ai-edge/mediapipe> at commit
`3a2602c8410c45c2f2563bf1a5718752d9e89615`, unmodified (12331 bytes, git
blob `0e03e3911e0ac02c72ed527b34efe250f0fb9bef`, SHA-256
`8707eef0533987efc5b155d64761eeb6e20793f50b9bd1a68dad1cf4719d0ed8`). After
the Apache-2.0 text it carries a notice for files under
`tasks/cc/text/language_detector/custom_ops/utils/utf/`, which this model
does not contain. Google's card states the model's licence (above); no
licence file ships inside or beside the task bundle.

There is no NOTICE file: at that commit the mediapipe repository has none,
at its root or anywhere in its tree, and the task bundle holds none.

## Use in Garim

Points on a face's surface and the head's pose, for drawing a mask on the
face (ADR-0024). The presence logit may gate whether the mask is drawn,
never whether a face is covered. No other use.
