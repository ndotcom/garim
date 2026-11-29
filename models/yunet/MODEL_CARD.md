# YuNet face detector

## What it is

YuNet is the face detector from OpenCV Zoo. It finds where faces are in a
picture and gives a box, a score and five landmark points per face. It
computes no identity, embedding or attribute.

## Files

| File | Bytes | SHA-256 | Upstream README |
| --- | --- | --- | --- |
| `face_detection_yunet_2023mar.onnx` | 232589 | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` | "has fixed input shape" (line 11) |
| `face_detection_yunet_2026may.onnx` | 229738 | `ebafce4e3c118d6554634be5c27ab333b4c047a9a8c3faf1d7cf93101c22f0f0` | "the default model with **dynamic input shape**"; "It is re-exported from `face_detection_yunet_2023mar.onnx` with static H/W dims replaced by symbolic dims, allowing inference at any resolution without resizing." (line 10) |

Upstream: <https://github.com/opencv/opencv_zoo>, commit
`48b10fa505aeb51fbd127fc60a5c660040e823b7`, directory
`models/face_detection_yunet/`. Line numbers on this card refer to that
directory's `README.md` at that commit.

Spike S2 (roadmap task 0.7) keeps one file and removes the other (ADR-0006).

## Licence

`LICENSE` in this directory is upstream's file, unmodified (git blob
`4cdf89a445b7e84d2352700309440f8428be5f71`; MIT, "Copyright (c) 2020 Shiqi
Yu"). The upstream README says (line 69): "All files in this directory are
licensed under [MIT License](./LICENSE)." The zoo's top-level licence
(Apache-2.0) covers the rest of the zoo.

There is no NOTICE file: at the pinned commit, neither the
`models/face_detection_yunet/` directory nor the repository root contains
one.

## Training data and the open question

The upstream README does not tell the two files apart on training; line 10
says the 2026may file is a re-export of the 2023mar file. It says:

- line 3: "YuNet is a light-weight, fast and accurate face detection model,
  which achieves 0.834(AP_easy), 0.824(AP_medium), 0.708(AP_hard) on the
  WIDER Face validation set."
- line 7: "Model source:
  [here](https://github.com/ShiqiYu/libfacedetection.train/blob/a61a428929148171b488f024b5d6774f93cdbc13/tasks/task1/onnx/yunet.onnx)."
- line 9: "For details on training this model, please visit
  https://github.com/ShiqiYu/libfacedetection.train."
- lines 17 to 21 give a second table, from the zoo's own evaluation tool,
  with Easy/Medium/Hard AP 0.8844/0.8656/0.7503 for "YuNet".

WIDER FACE is published as "Creative Common License (cc by-nc-nd)".
Whether weights inherit a dataset's terms is unsettled. The maintainer
accepted this risk on 2026-11-29 (ADR-0006). This is not legal advice.

## Input and output

From the upstream README and the demo code in the same directory at the
pinned commit:

- Face size: "This model can detect **faces of pixels between around 10x10
  to 300x300** due to the training scheme." (README line 8)
- Input size: the 2023mar file has a fixed input shape and the 2026may file
  symbolic `height` and `width` dims (README lines 10 and 11). The demo
  creates the detector with `inputSize=[320, 320]` (`demo.py`, `[w, h]` per
  `yunet.py` line 15) and then calls `setInputSize([w, h])` with the image's
  own size (`demo.py`).
- Output: the demo reads each detection as a box `det[0:4]` drawn as
  x, y, width, height, five landmarks `det[4:14]` as (x, y) pairs, and the
  score as `det[-1]` (`demo.py`, `visualize`). The landmark order in
  `demo.py` is right eye, left eye, nose tip, right mouth corner, left mouth
  corner.
- The demo decodes the model through OpenCV's `cv.FaceDetectorYN`
  (`yunet.py`), which also applies the score threshold, NMS and top-k. The
  raw ONNX tensor names, shapes, input colour order and normalisation are
  not stated upstream.

## Use in Garim

Primary face detector (ADR-0006). No other use.
