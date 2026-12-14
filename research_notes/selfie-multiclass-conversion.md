# The multiclass selfie segmenter: Garim's conversion to ONNX, and its reproduction (2026-12-13 and 2026-12-14)

Scope: how `models/selfie_multiclass/selfie_multiclass_256x256.onnx` was
made, how it was made again, and what was compared (ADR-0028, amendment of
2026-12-14). The bundled file is the one a measurement trial made on
2026-12-13, the file ADR-0028's amendment names by its hash; on 2026-12-14
the conversion was repeated from the same source with the scripts in
`selfie-multiclass-conversion/` beside this note. Both on an Apple M1
(macOS 26.6.2, arm64), outside the repository, with no camera. The
canonical-form script is the landmark model's, unchanged
(`landmark-model-conversion/canon.py`).

## Source

| What | Bytes | SHA-256 |
| --- | --- | --- |
| `selfie_multiclass_256x256.tflite` from `https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_multiclass_256x256/float32/1/selfie_multiclass_256x256.tflite` | 16371837 | `c6748b1253a99067ef71f7e26ca71096cd449baefa8f101900ea23016507e0e0` |
| Google's card, `https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Multiclass%20Segmentation.pdf` | 1378158 | `59372fce0666d4c75b3877540fa77f80ac4b2a0f75e914711417f85fc490a9e6` |

The TFLite was downloaded on 2026-12-13; the copy used on 2026-12-14 was
checked against the hash above that day. Float32 is the only variant
Google publishes for this model.

## Tools

- **The trial (2026-12-13), which made the bundled file:** Python 3.14.4,
  tensorflow 2.22.0, tf2onnx 1.17.0, onnx 1.23.2 (the rest as pip
  resolved them; not recorded in full).
- **The reproduction (2026-12-14):** Python 3.12.13 in a fresh virtual
  environment, the same three versions, and with them protobuf 7.37.0,
  numpy 2.5.5, flatbuffers 26.12.11, keras 3.16.0, ml_dtypes 0.7.0;
  onnxruntime 1.31.0 for the comparison only. Exactly as in
  `selfie-multiclass-conversion/requirements.txt`.

No MediaPipe file is needed: the multiclass TFLite has no custom
operation.

## The two steps

```sh
python -B -I convert.py src/selfie_multiclass_256x256.tflite out/conv1.plain.onnx
python -B -I explicit_pads.py out/conv1.plain.onnx out/conv1.onnx
```

1. `convert.py`: `tf2onnx.convert.from_tflite(..., opset=18)`; fails if a
   node outside the standard ONNX domain remains (none did). tf2onnx's
   optimizer reported "Cast -26 (26->0), Const -37 (233->196), Identity -1
   (1->0), Reshape -24 (44->20), Transpose -328 (364->36)" (`conv1.log`,
   `conv2.log`, the virtual environment's path shown as `<venv>`).
2. `explicit_pads.py`: writes `pads` = 0 on each Conv, AveragePool and
   MaxPool that leaves the attribute out (zero padding in ONNX's
   definition), because ONNX Runtime's CoreML provider, building an
   MLProgram, refuses such a node (for this file, in the probe's log:
   "Unable to parse ML Program: in operation
   model/segmentation_model_3/fpn_3/separable_conv2d_25/BiasAdd;…:
   Required param 'pad' is missing", the operation's long name shortened
   here). It rewrote 32 Conv nodes. The model is saved after ONNX's
   shape inference, which adds 233 `value_info` entries. The trial's
   script did the same and also handled `auto_pad` SAME, which this file
   does not have; `explicit_pads.py` refuses such a node instead.

## Files

| File | Bytes | SHA-256 |
| --- | --- | --- |
| the trial's step 1 output (the bundled file's intermediate; not committed) | 16454495 | `4ffdf542868c678a8d4f2c44e19a3bb6a66e5a4150eb6bbd27f29dcf7a6db04c` |
| the trial's step 2 output, **bundled** | 16504515 | `ba51082d36689b9e2a27ee4685161f03d03c664ca608f0ce33669a8bab3b53fa` |
| reproduction, step 1, run 1 | 16454485 | `6107274fda36b73f0db0bbe0db299ce370fff6c0cac2e4cd4beb3b1aa4eb744a` |
| reproduction, step 1, run 2 | 16454510 | `5c923b012347ff7ce36bbc3b13b76cd2744ea0f7c1713f13c924ad54a03449bd` |
| reproduction, step 2 on run 1 | 16504505 | `891629bb5ebfa5adf92a2e63844cf81ae71bc85e043a10627a83e45218e733b7` |
| `explicit_pads.py` on the trial's step 1 output | 16504515 | `ba51082d36689b9e2a27ee4685161f03d03c664ca608f0ce33669a8bab3b53fa` |

## What is reproducible, and what is not

- **Step 1's bytes are not.** The two runs of 2026-12-14 differ from each
  other and from the trial's: tf2onnx generates names from a counter, as
  it did for the landscape and landmark models. Producer ("tf2onnx",
  "1.17.0 None"), IR version 8, opsets (`ai.onnx` 18, `ai.onnx.ml` 2), the
  doc string ("converted from selfie_multiclass_256x256"), 234 nodes and
  196 initializers are equal in all three; their sizes differ (16454495,
  16454485 and 16454510 bytes) with the generated names.
- **Step 1's canonical form is.** `canon.py IN OUT`, then `shasum -a 256`,
  gives
  `b60081676f80fb17c3547ddaa602f2524f9a6162a9f95484ffa4b281e4edfb6d` for
  the trial's intermediate (itself made under Python 3.14.4) and for both
  runs of 2026-12-14. The canonical form of all three was computed on
  2026-12-14 under Python 3.12.13 with onnx 1.23.2; no canonical hash was
  recorded by the trial. Each canonical file is 16303156 bytes.
- **The canonical form is taken before step 2, not after.** `canon.py`
  renames initializers, nodes and node outputs, but not the names in
  `value_info`, which step 2's shape inference adds; after step 2 the
  canonical form would still carry tf2onnx's generated names there.
- **Step 2 is deterministic.** `explicit_pads.py` on the trial's
  intermediate gives the bundled file's exact bytes.
- **Same outputs.** `ort_compare.py out/conv1.onnx selfie_multiclass_256x256.onnx`
  (ONNX Runtime 1.31.0, CPU, one thread, ten uniform inputs in [-1, 1),
  `default_rng(0)`): bit-identical outputs on all ten (largest difference
  0.0); output values between -1.91 and 3.09 on these inputs.

## Measured by the trial and the probe (not redone here)

From the trial's and the runtime probe's notes of 2026-12-13 and
2026-12-14 (outside the repository):

- Against Google's TFLite (ai-edge-litert 2.4.1, XNNPACK, one thread) on
  20 frames of a recording, the intermediate's output `Identity` (ONNX
  Runtime 1.32.0, CPU, one thread): largest difference 5.9e-05; both
  files give values from -2.413 to 4.218, and the six values of a pixel
  do not sum to 1 (the share within 1e-3 of 1: 0.00001): logits. Step 2
  changes no output: on 60 frames the padded copy equals the intermediate
  bit for bit on the CPU provider.
- On the product's ONNX Runtime 1.31.0 through `ort` 2.0.0-rc.15 (Apple
  M1, intra-op spinning off, 300 timed runs after 30 warm-up, one-minute
  load average under 4), per row and the file it ran (the probe's
  `bench.log`):
  - CPU one thread, median 130.6 ms, and CPU four threads, 43.0 ms: the
    file WITHOUT step 2 (the trial's intermediate, `4ffdf542…b04c`). No
    CPU timing was taken on the bundled file. The two files give
    bit-identical outputs on the CPU provider (step 2 changes no
    arithmetic), but their run times were not compared.
  - CoreML MLProgram (compute units ALL), 18.7 ms: the bundled file
    (`multiclass_pads.onnx`, `ba51082d…53fa`); 217 of 220 nodes placed on
    CoreML in 4 partitions, 220 as ONNX Runtime counted them in that run
    (its log line "number of nodes in the graph: 220").
  - The file without step 2 does not build as an MLProgram (the same
    run, compute units ALL, CPUAndGPU and CPUOnly).

## Redoing it

1. Download the TFLite and check its hash (above); put it in `src/`.
2. `python3.12 -m venv venv; ./venv/bin/python -I -m pip install -r requirements.txt`.
3. Run the two steps (above), twice if wanted.
4. `canon.py` on each step 1 output; `shasum -a 256`; expect
   `b6008167…edfb6d`.
5. `ort_compare.py` with a step 2 output and the bundled file.

## Not measured

- Why tf2onnx's generated names change between runs.
- Any machine other than the M1.
