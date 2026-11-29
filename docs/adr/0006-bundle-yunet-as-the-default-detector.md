---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [research report §1, §9.9 and §10, research_notes face_detection_tracking.md, roadmap 0.3]
informed: [contributors]
---

# Bundle YuNet as the default face detector; defer the MediaPipe-only build

## Context and Problem Statement

Phases 0 to 2 need exactly one model: a face detector. The report adopted
YuNet as the primary detector and left one question open: YuNet was trained
on WIDER FACE, and `licensing.md` promises an optional "MediaPipe-only"
build for distributors who worry about that. Roadmap task 0.3 settles this
first, because it shapes tracks A2, A3 and spike S2.

## Decision Drivers

- Invariant 1: the cover does not come off by accident.
- Invariant 3: no network except the updater, so no download at run time.
- Invariant 5 and ADR-0001: every bundled file is redistributable under
  GPL-3.0-or-later, with a licence its authors stated.
- The detector runs on every frame and must leave time for the rest.

## Considered Options

1. Bundle YuNet.
2. Bundle a more accurate WIDER FACE detector: RetinaFace-MobileNet,
   CenterFace or yolov5-face.
3. BlazeFace only (converted to ONNX), no YuNet.
4. Ship no detector; download YuNet at first run.
5. Maintain a default build and a MediaPipe-only build from the start.

## Decision Outcome

Chosen option: "Bundle YuNet", because it is the fastest detector the
report finds usable as the sole detector, with an explicit licence (MIT)
and a published CPU timing, and it needs no network. BlazeFace is faster
but puts half-exited and turned faces out of scope.

- Source: `opencv_zoo/models/face_detection_yunet/`. Task 0.6 adds both
  `face_detection_yunet_2023mar.onnx` and `face_detection_yunet_2026may.onnx`
  (upstream's default, dynamic input shape) with their hashes. Spike S2
  loads both in `ort` and in `tract`, times both, and removes one: the one
  that fails in either runtime, or 2026may if both pass, because the cited
  timing, the cited accuracy and obs-detect all describe 2023mar. If no
  file runs in both runtimes, the file that runs in `ort` is kept and the
  role of `tract` in ADR-0007 is reopened, not this choice.
- No other model is added in phases 0 to 2.
- The MediaPipe-only build is deferred. It is decided again with the first
  MediaPipe asset bundled (4A or 4B, whichever lands first).
- Of the report's two mitigations for the dataset question (§9.9: that
  build, or a lawyer's review), neither is taken now. The maintainer
  accepted the risk on 2026-11-29.
- Accepting this ADR amends `licensing.md` ("Bundled set today" and the
  MediaPipe-only sentence), the list of rule changes in roadmap §6, and
  roadmap tasks 0.6 (both files) and 0.7 (what S2 does with them).

### Consequences

- Good, because one detector is built, tested and benchmarked.
- Bad, because an unsettled question stays open: WIDER FACE is published
  as "Creative Common License (cc by-nc-nd)". If weights were held to
  inherit a dataset's terms, those terms would be further restrictions that
  GPLv3 section 10 does not allow. No court or upstream has said so. This
  is a recorded risk, not legal advice. `MODEL_CARD.md` states it.
- Bad, because a distribution's main archive may refuse the package with
  the model in it. Garim distributes directly (ADR-0003).
- License consequence: adds YuNet's MIT `LICENSE` under `models/yunet/` and
  an entry in `models/MANIFEST.toml` whose `source` is pinned to the commit
  cited below. No change to `deny.toml`.

### Confirmation

`check-model-licenses.sh` passes with `models/yunet/` present;
`license-auditor` reviews task 0.6; S2 records which file was kept and why.

## Pros and Cons of the Options

### Bundle YuNet

- Good, because the report cites 0.69 ms at 160×120 on a 12700K, which
  leaves room for a tracker and landmarks, and its model directory says
  "All files in this directory are licensed under MIT License".
- Bad, because its cited WIDER FACE hard AP (0.750 to 0.768) is lower
  than that of the three detectors in option 2, so the tracker and the
  cover policy carry the hard cases (report §9.5).

### A more accurate WIDER FACE detector

- Good, because the report cites hard AP of 80.6 to 86.6 for
  RetinaFace-MobileNet, 78.2 for CenterFace and 80.5 for yolov5-face.
- Bad, because RetinaFace's weights have no stated licence and no
  published CPU timing; CenterFace has been unmaintained since 2021;
  the report gives no CPU timing for yolov5-face; and all three share the
  WIDER FACE question.

### BlazeFace only

- Good, because its model card says Apache-2.0 and "trained and evaluated
  on consented images".
- Bad, because the same card puts faces less than 70% inside the frame,
  smaller than 20% of the image side, or turned more than 90° out of
  scope; the report ruled it out as a sole detector.
- Bad, because ONNX Runtime does not read `.tflite`, so the file must be
  converted, and because Debian's unofficial ML policy draft would not
  class it as free either (its training data is not published).

### Download at first run

- Good, because digiKam (in Debian), Frigate and blurcam do this.
- Bad, because it opens a socket outside the updater (invariant 3).

### Both builds from the start

- Bad, because it doubles the detector work before a pipeline exists.

## More Information

- YuNet: <https://github.com/opencv/opencv_zoo/tree/48b10fa505aeb51fbd127fc60a5c660040e823b7/models/face_detection_yunet>;
  training code: <https://github.com/ShiqiYu/libfacedetection.train>.
- WIDER FACE terms: <http://shuoyang1213.me/WIDERFACE/>,
  <https://huggingface.co/datasets/CUHK-CSE/wider_face>.
- BlazeFace card: <https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20(Short%20Range).pdf>.
- Precedents: obs-detect (GPL-2.0, archived 2024-12) bundles the 2023mar
  file; digiKam downloads it
  (<https://sources.debian.org/src/digikam/4:9.1.0-1/core/data/dnnmodels/dnnmodels.conf/>);
  Frigate downloads it
  (<https://github.com/blakeblackshear/frigate/blob/58600ad642c26dbc7049bbc218f6c82d85e15afb/frigate/data_processing/common/face/detector.py>).
  They disagree on bundling; none refuses YuNet.
- Debian ML policy draft: <https://salsa.debian.org/deeplearning-team/ml-policy/-/raw/master/ML-Policy.rst>.
- Outcome of spike S2 (2026-11-30, PR #19): both files ran in `ort` and in
  `tract` on linux-x64, linux-arm64, osx-arm64, win-x64 and win-arm64 and
  the outputs agreed (figures in ADR-0007), so 2026may was removed by the
  rule above and 2023mar is the bundled detector. `tract` itself was then
  removed (ADR-0007, "One runtime").
- Not verified: the SHA-256 of either file (computed in 0.6). The accuracy and speed figures
  are the report's citations, not measurements made here.
- Relates to ADR-0001, ADR-0003, ADR-0007.
