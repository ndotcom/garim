# Selfie Segmenter, multiclass (Google's MediaPipe multiclass selfie segmenter, converted to ONNX by Garim)

## What it is

Google's MediaPipe multiclass selfie segmenter, 256 x 256. Given a frame
scaled to 256 x 256, it gives, per pixel, six unnormalised values
(logits), one for each of six classes: background, hair, body-skin,
face-skin, clothes, others.

Garim uses it for person segmentation for the background effect (blur or
a picture behind the person, ADR-0028 and its amendment of 2026-12-14):
where a person is, never who. Of the six values Garim computes ONE number
a pixel, `1 - softmax(logits)[background]`, how likely the pixel belongs
to a person; that per-frame matte lives only in per-frame buffers and is
never written to disk, logged or sent. Garim never uses the model to tell
people apart or to recognise anyone; Google's card says "Any form of
surveillance or identity recognition is explicitly out of scope and not
enabled by this technology." (p. 2).

## Files

| File | Bytes | SHA-256 |
| --- | --- | --- |
| `selfie_multiclass_256x256.onnx` | 16504515 | `ba51082d36689b9e2a27ee4685161f03d03c664ca608f0ce33669a8bab3b53fa` |

This file is **modified**: converted from TFLite to ONNX by Garim (Apache
License 2.0, section 4(b)), with explicit zero padding written into the
32 convolutions that left their padding out (below). The computation and
its weights are those of Google's file (tf2onnx translated and simplified
the operations; the padding rewrite changes no output).

## Where it comes from

- URL:
  <https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_multiclass_256x256/float32/1/selfie_multiclass_256x256.tflite>
- 16371837 bytes, SHA-256
  `c6748b1253a99067ef71f7e26ca71096cd449baefa8f101900ea23016507e0e0`
  (downloaded 2026-12-13; the hash checked again 2026-12-14). Float32 is
  the only variant Google publishes for this model.

What Google's file says of itself:

- Its embedded `labels.txt`, one label a line, in output order:
  `background`, `hair`, `body-skin`, `face-skin`, `clothes`, `others`.
- Its input normalisation: mean 127.5 and std 127.5, so the input is RGB
  in [-1, 1].
- Its `SEGMENTER_METADATA` names the activation SOFTMAX, which MediaPipe
  applies after the model. The bundled file does **not** apply it: its
  output is unnormalised (logits), measured between -2.41 and 4.22 on
  test frames, the six values of a pixel not summing to 1 (Google's
  TFLite gives the same values). Garim applies the softmax itself, for
  the background value only (above).

The normalisation and the activation were read by hand from the
flatbuffer's bytes, not with MediaPipe's metadata parser (not verified
with that parser); the measured output range and the input range Garim
feeds agree with them.

## How the file was made

Two steps, by Garim's own scripts in
`research_notes/selfie-multiclass-conversion/`:

```sh
curl -fLO https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_multiclass_256x256/float32/1/selfie_multiclass_256x256.tflite
shasum -a 256 selfie_multiclass_256x256.tflite
# c6748b1253a99067ef71f7e26ca71096cd449baefa8f101900ea23016507e0e0  selfie_multiclass_256x256.tflite
mkdir src out
mv selfie_multiclass_256x256.tflite src/
python -B -I convert.py src/selfie_multiclass_256x256.tflite out/selfie_multiclass_256x256.plain.onnx
python -B -I explicit_pads.py out/selfie_multiclass_256x256.plain.onnx out/selfie_multiclass_256x256.onnx
```

1. `convert.py` calls `tf2onnx.convert.from_tflite(..., opset=18)`, the
   opset of the landscape file and the landmark model. The file has no
   custom operation, so no hand repair is made; the script fails if a
   node outside the standard ONNX domain remains (none did).
2. `explicit_pads.py` writes `pads` = 0 on each Conv, AveragePool and
   MaxPool without a `pads` attribute (zero padding by ONNX's definition):
   32 Conv nodes. ONNX Runtime's CoreML provider refuses such nodes when
   it builds an MLProgram, and the file as converted does not build as
   one. The model is saved after ONNX's shape inference, which adds the
   inferred shapes (`value_info`).

Tool versions:

- **The bundled file** was made on 2026-12-13 with Python 3.14.4,
  tensorflow 2.22.0, tf2onnx 1.17.0 and onnx 1.23.2 (the trial's
  scripts, which did the same two steps).
- **The reproduction** of 2026-12-14 used Python 3.12.13 on macOS arm64
  (Apple M1) with the same three, and, resolved by pip with them,
  protobuf 7.37.0, numpy 2.5.5, flatbuffers 26.12.11, keras 3.16.0,
  ml_dtypes 0.7.0 (onnxruntime 1.31.0 for the comparison). The full list
  is `research_notes/selfie-multiclass-conversion/requirements.txt`.

### Reproducibility

tf2onnx's output bytes differ from run to run (it generates names from a
counter, as for the landscape and landmark models), so the bundled file's
bytes are not made again by a new conversion. What was found:

- The bundled file's intermediate (step 1's output; 16454495 bytes,
  SHA-256 `4ffdf542868c678a8d4f2c44e19a3bb6a66e5a4150eb6bbd27f29dcf7a6db04c`;
  not committed) and two fresh conversions of 2026-12-14 have the same
  canonical form: the file after
  `research_notes/landmark-model-conversion/canon.py` (the same script,
  unchanged), whose SHA-256 is

  `b60081676f80fb17c3547ddaa602f2524f9a6162a9f95484ffa4b281e4edfb6d`

  for all three.
- The canonical hash holds for step 1's output, not for the bundled file:
  `canon.py` does not rename the names in `value_info`, which step 2's
  shape inference adds, so after step 2 the canonical form would still
  carry tf2onnx's generated names.
- Step 2 is deterministic: `explicit_pads.py` on the bundled file's
  intermediate gives exactly the bundled file's bytes (`ba51082d…53fa`).
- A fresh conversion (both steps) and the bundled file give bit-identical
  outputs on ten uniform random inputs in [-1, 1) with ONNX Runtime
  1.31.0 on the CPU provider, one thread
  (`research_notes/selfie-multiclass-conversion/ort_compare.py`).

## Input and output

The file: ONNX IR version 8, opsets `ai.onnx` 18 and `ai.onnx.ml` 2,
producer name "tf2onnx" with version string "1.17.0 None", 234 nodes
(Conv 85, Transpose 36, Relu 31, Add 25, Reshape 20, Mul 18, Softmax 6,
ReduceSum 6, Resize 6, ConvTranspose 1), 196 initializers. Only standard
ONNX operations; it loads in ONNX Runtime 1.31.0's CPU provider.

| Name | Element type | Shape | Meaning |
| --- | --- | --- | --- |
| input `input_29` | float32 | `[1, 256, 256, 3]` | the frame, RGB, values in [-1, 1], rows top to bottom (NHWC) |
| output `Identity` | float32 | `[1, 256, 256, 6]` | six logits a pixel, in the label order above; not probabilities |

The batch dimension is fixed at 1 (the TFLite's own shape).

## Equivalence with Google's file

Measured on 2026-12-14 on an Apple M1: the bundled file's intermediate
(ONNX Runtime 1.32.0 in Python, CPU, one thread) against Google's TFLite
(ai-edge-litert 2.4.1, XNNPACK, one thread) on 20 frames of a recording:
largest difference of the six outputs 5.9e-05; both give values from
-2.413 to 4.218. The padding rewrite changes no output (bit-identical on
the CPU provider on 60 frames, 2026-12-13), so the same holds for the
bundled file. That is float32 rounding between two runtimes.

Time per run (Apple M1, macOS 26.6.2, the product's ONNX Runtime 1.31.0
through `ort` 2.0.0-rc.15, intra-op spinning off, 30 warm-up and 300 timed
runs on synthetic inputs, one-minute load average under 4 before each
row, 2026-12-14), each row with the file it ran:

- CPU, one thread, median 130.6 ms, and CPU, four threads, 43.0 ms: the
  file as converted, WITHOUT the padding rewrite (the intermediate,
  `4ffdf542…b04c`). No CPU timing was taken on the bundled file. The two give
  bit-identical outputs on the CPU provider, since the rewrite changes no
  arithmetic; their run times were not compared.
- CoreML execution provider as an MLProgram (compute units ALL), median
  18.7 ms: the bundled file. 217 of 220 nodes were placed on CoreML (4
  partitions); 220 as ONNX Runtime counted them in that run, against the
  file's 234.
- The file without the padding rewrite does not build as an MLProgram
  (compute units ALL, CPUAndGPU and CPUOnly).

The measurements behind this card, with the scripts to redo the
conversion and the comparison, are in
`research_notes/selfie-multiclass-conversion.md`.

## Google's model card

"Model Card Multiclass Segmentation",
<https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Multiclass%20Segmentation.pdf>
(5 pages, SHA-256
`59372fce0666d4c75b3877540fa77f80ac4b2a0f75e914711417f85fc490a9e6`; read
2026-12-13 and 2026-12-14). Page numbers below are the card's.

- Authors "Adel Ahmadyan, Google"; model date May 10, 2023; licence:
  "LICENSED UNDER Apache License, Version 2.0" (p. 1).
- It "classifies each pixel as [background, hair, body, face, clothes,
  others]. Supports single or multiple people in the frame, selfies and
  full body images." (p. 1). Model type "Vision Transformer Neural
  Network" (p. 1).
- Output: "Segmentation mask, represented as tensor of probabilities as
  float values in [0, 1] range of the size [256x256x6]" (p. 1). The file
  itself gives logits (above); its metadata names the softmax that
  MediaPipe applies.
- Applications "Human segmentation from images/videos in interactive
  entertainment, and video conferencing applications."; out of scope
  "applications that require pixel perfect masks" and "Any form of
  surveillance or identity recognition is explicitly out of scope and not
  enabled by this technology." (p. 2).
- Limitations: "When degrading the environment light, backlit subjects,
  adding noise, or fast motions, or including large occluders, one can
  expect degradation of quality of the predicted mask." (p. 2).
- Training: "Model is trained on thousands of samples with diverse
  identities (i.e. unique subjects), various blendshape combinations
  representing both common and random expressions and transformations
  (e.g. rotations)." (p. 2). It names no training dataset, states no
  restriction on use, and has no sentence about consent (the landscape
  file's card speaks of "consented images of people"; this one does not).
  The terms of the training data are not stated. The weights are
  published by Google under Apache-2.0; this is recorded as ADR-0006
  recorded what is known of YuNet's training data. This is not legal
  advice.
- Evaluation: "918 images, totalling 1902 instances" (p. 3); mean IoU
  77.23 for the 256 model (p. 4).

Google's MediaPipe documentation
(<https://developers.google.com/edge/mediapipe/solutions/vision/image_segmenter>)
links the model's card at
<https://huggingface.co/litert-community/MediaPipe-ImageSegmenter-Selfie-Multiclass>,
which is tagged Apache-2.0 and lists `selfie_multiclass_256x256.tflite`
with 16371837 bytes and SHA-256 `c6748b12…e0e0`, the file this one was
converted from (read 2026-12-13 for the trial; not re-read for this
card).

## Licence

Apache License 2.0. `LICENSE` in this directory is the root `LICENSE` file
of <https://github.com/google-ai-edge/mediapipe> at commit
`bc2d6a3f6cb46c429247e7643ffa7dc334957dad`, unmodified (12331 bytes, git
blob `0e03e3911e0ac02c72ed527b34efe250f0fb9bef`, SHA-256
`8707eef0533987efc5b155d64761eeb6e20793f50b9bd1a68dad1cf4719d0ed8`; the
same bytes as `models/selfie_segmenter_landscape/LICENSE`). After the
Apache-2.0 text it carries a notice for files under
`tasks/cc/text/language_detector/custom_ops/utils/utf/`, which this model
does not contain. Google's card states the model's licence (above); no
licence file ships inside the TFLite.

There is no NOTICE file: at that commit the mediapipe repository has none,
at its root or anywhere in its tree (as recorded for the landscape file),
and none is inside the TFLite: the only file packed in it is `labels.txt`
(51 bytes), and no string in it contains "licen", "copyright" or "Apache"
(checked 2026-12-14 with `strings` and `unzip -l`).

## Use in Garim

Person segmentation for the background effect: where a person is, never
who (ADR-0028). Only the person weight `1 - softmax(logits)[background]`
leaves the type that runs the model (`MulticlassSegmenter`); the other
classes are read to compute it and for nothing else: no class map, no
per-class value and no region of hair, skin or face is returned, logged,
written or shown. No other use.
