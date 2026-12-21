---
status: "accepted"
date: 2026-12-04
decision-makers: [maintainer]
consulted: []
informed: []
---

# A face landmark model, converted by Garim from Google's Face Landmarker, and MediaPipe's pose solver ported to Rust

> **Accepted by the maintainer on 2026-12-05** ("다 승인", "all approved",
> in answer to the coordinator's list of what awaited them, which named this
> ADR's pull request), together with the rule texts under "What the rules
> need", which the same change puts into `licensing.md`,
> `privacy-invariants.md` and ADR-0019.

## Context and Problem Statement

The style 마스크 is to become a health mask worn on the face, drawn in 3D
(maintainer, 2026-12-04; its own ADR follows). Drawing it needs the lower
face's surface and the head's pose in every frame. ADR-0006 bundles YuNet,
which gives a box and five points. Which landmark model, in what file, and
how is the pose computed?

## Decision Drivers

- Invariant 5: every bundled weight is redistributable under GPL-3.0-or-later.
- ADR-0007: one inference runtime (ONNX Runtime through `ort`).
- Invariant 2: where a face is, never who; no template.
- The shipped file must be one Garim can make again from the publisher's file.
- 720p30 on the reference machines.

## Considered Options

1. **Google's Face Landmarker v2 landmark network** (the member
   `face_landmarks_detector.tflite` of `face_landmarker.task`, float16,
   version 1; Apache-2.0), **converted to ONNX by Garim** with tf2onnx:
   478 points with depth and a presence logit.
2. The same network as a third party's ready ONNX file. Measured:
   bit-identical weights to Garim's conversion. Lost: Garim could not show
   how that file was made.
3. MediaPipe's own runtime (TFLite). Lost: a second runtime, against ADR-0007.
4. A 68-point model (OpenSeeFace's is the permissively licensed one, BSD-2).
   Lost: contour points give no surface (no depth, nothing on the cheeks or
   under the chin) and no canonical 3D model to solve a pose against.
5. No landmark model: place the mask from YuNet's five points. Lost: measured
   in a prototype, the chin is left bare in 43 of 96 frames.

## Decision Outcome

Chosen option: 1.

- **The file.** `models/face_landmarks_detector/face_landmarks_detector.onnx`
  (4,921,003 bytes), made from the publisher's bundle
  (`storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task`,
  3,758,596 bytes, SHA-256 `64184e22…bc9ff`; member SHA-256 `c7d54204…bd43d5`)
  with `tf2onnx.convert --tflite … --opset 18` (tensorflow 2.21.0, tf2onnx
  1.17.0, onnx 1.22.0). The conversion is **not byte-reproducible**: two runs
  give the same graph and bitwise equal weights but different generated
  names. `MANIFEST.toml` pins the committed file's SHA-256; a canonical form
  with the names normalised has one hash across runs (`78315e1f…`), and that
  equality, checked by hand, is the reproducibility claim. Parity with the
  TFLite file: 0.0005 px.
- **What is used.** The 478 points and the presence logit. The model's
  tongue output is not read. The bundle's face detector and its blendshape
  network are not bundled and not used (no expression inference).
- **The crop and the projection** are MediaPipe's, ported to Rust in one
  file (`garim-vision/src/landmarks.rs`): from
  `calculators/tensor/image_to_tensor_utils.cc`,
  `image_to_tensor_converter_opencv.cc` (Copyright 2020),
  `calculators/tensor/tensors_to_landmarks_calculator.cc` and
  `calculators/util/landmark_projection_calculator.cc` (Copyright 2019),
  google-ai-edge/mediapipe@3a2602c8, Apache-2.0: one header block naming the
  four with both copyright lines and a notice of changes; one
  `THIRD_PARTY.md` row.
- **The pose** is MediaPipe's weighted orthogonal Procrustes solver
  (`modules/face_geometry/libs/geometry_pipeline.cc`,
  `procrustes_solver.cc`, cited in the code at commit dd1d0716, the 1.3.0
  release, where these files are byte-identical to the commit above;
  Apache-2.0), ported to Rust in f32 as
  the original, with the 33 weighted canonical points and their weights from
  `data/geometry_pipeline_metadata_landmarks.pbtxt` as constants: headers
  kept, `THIRD_PARTY.md` rows. The 3x3 singular value decomposition is
  Garim's own one-sided Jacobi iteration with LAPACK's stopping rule
  (`sgesvj.f`), not a new dependency. An f32 port was measured at 1.2e-4
  degrees from MediaPipe's own matrices on 83 synthetic fixtures.
  **Then the pose is refined on the picture:** three Gauss-Newton steps on
  the reprojection of the same 33 weighted points through the same camera
  (rotation and translation; the scale kept), Garim's own code. MediaPipe's
  fit adds the model's depth along the camera's optical axis, while that
  depth runs about along the line of sight to the face, so a face away from
  the picture's centre gets a wrong turn: 6.8, 12.8, 18.3 and 21.1 degrees
  of yaw at 10, 20, 30 and 35 degrees off the axis on drawings with a known
  pose (MediaPipe's own matrix and the port alike; reported upstream as
  google-ai-edge/mediapipe issue 4759 and closed without a fix). With the
  refinement the mask sits better in the picture: on those drawings the
  mouth is placed within 0.03 of the distance between the eyes instead of
  0.13, the chin within 0.07 instead of 0.13. That is the claim; truer
  angles in general are not claimed (the camera's field of view is not
  known, and past 45 degrees of yaw both fits turn 4 to 8 degrees too
  little). A face with less than 12 pixels between the eye corners gets no
  pose and so no mask (about 3 m from a 720p camera). The step itself is
  the usual one (OpenCV's `solvePnPRefineVVS`); the fixed count follows
  PTAM's tracker. Measured in float32 as specified: no failure in 154,000
  refinements; three steps within 0.68 degrees of ten.
- **One dev-dependency:** `png = "0.18"` for `garim-vision`'s tests, to read
  thirteen committed synthetic drawings (about 0.5 MB as PNG, about 33 MB as
  raw images) that the parity test compares with MediaPipe's landmarks. The
  crate is already in the lock through `eframe`; nothing is added to what
  ships.
- **State across frames** (new; see the rules below): per face that is
  given landmarks, at most two: the crop's centre, size and rotation, the
  smoothing filter's state for the 478 points, and one on/off bit. Bounded,
  reset when the face has no landmarks in a frame and on a new capture
  generation, freed with the track, never logged, written, compared with
  anything or matched across faces or time. It is where a face is and how it
  is turned, for the next frame only; it is not a template of a person.
  The smoothing filter itself (MediaPipe's one-euro filter, already in the
  repository for the artwork placement of ADR-0015) lives in `garim-core`
  and is public there, so that `garim-vision` and `garim-render` share one
  copy.
  *Added by the coordinator on 2026-12-06 under the maintainer's delegation
  of 2026-12-02 (wording to be reviewed by them):* for the same reason the
  camera this ADR's pose is solved in is stated once in `garim-core` and is
  public there: its two numbers (the near plane at 1 cm and the tangent of
  half of the 63-degree vertical field of view, `CAMERA_NEAR_CM` and
  `CAMERA_TAN_HALF_FOV`) and the projection of a camera-space point to
  frame pixels (`project`), so that the pose's solver in `garim-vision`
  and the mask's geometry in `garim-render` read one copy and cannot
  disagree about where a posed point lands. No number changes: the solver
  keeps its arithmetic and takes the two constants from there. The
  63 degrees remain an assumption about the camera, not a measurement of
  it.
- **Cost.** 5.0 ms a face on an Apple M1, one thread (the macOS reference
  machine); a 2018-class laptop (the Windows and Linux reference) is not
  measured and is reported when one is. On a machine that cannot keep 30
  processed frames a second the picture updates less often, by the output
  loop's existing late-frame rule; no landmarks are predicted.

### What the rules need (approved with this ADR on 2026-12-05)

1. `licensing.md`, model weights: "the file comes from the upstream source
   written in `MANIFEST.toml`, **or was converted by Garim from that source
   with the conversion recorded in its MODEL_CARD.md**" (the bundle's URL,
   bytes and SHA-256; the member's SHA-256; the exact command and tool
   versions; the committed file's SHA-256; the canonical-form hash). No new
   manifest keys; the checker changes only a comment.
2. `privacy-invariants.md`: the state above as a second named exception to
   "landmarks live only in per-frame buffers"; and one sentence: a check on
   ONE face that fails and leaves that face covered by other means is not an
   `Err` on the hot path in the sense of the Neutral paragraph. [2026-12-21:
   under the health-mask style after the hold's first mask such a face is
   left as the frame is, not covered by other means; it is still not an
   `Err` (ADR-0004's amendment of 2026-12-21). (Entered by the coordinator;
   wording to be reviewed by the maintainer.)] (A failed
   model run is, and sends the neutral frame.)
3. ADR-0019: the second model's place beside YuNet's and its hash check
   before use; the packaging scripts carry the file from the slice that
   first loads it.

### Consequences

- Good, because one runtime stays; the file is one Garim made and can remake;
  a surface and a pose exist for a worn mask.
- Bad, because 4.9 MB more to ship; 5 ms a face; Python tools are needed to
  remake the file (not to build Garim); a second kind of state across frames.
- The presence value is not a face test (46 % of confidently detected
  tracks had a median presence below 0.5 in measurement): it may gate
  whether a mask is drawn, never whether a face is covered. [2026-12-21:
  after the hold's first mask a face without a mask is not covered, so the
  presence value then gates that too (ADR-0004's amendment of 2026-12-21).
  (Entered by the coordinator; wording to be reviewed by the maintainer.)]
- License consequence: Apache-2.0 for the model and the ported code; rows in
  `THIRD_PARTY.md`; no NOTICE (upstream ships none); the model card's silence
  on training data is recorded as ADR-0006 recorded YuNet's.

### Confirmation

The model's directory passes the licence check in CI; a test loads the model
and pins its output on a zero input; the landmark function matches
MediaPipe's landmarks on the synthetic drawings (0.5 px per point); the pose
before refinement matches MediaPipe's matrices on the 83 fixtures (1e-3
degrees), and after it recovers the applied pose of drawings away from the
centre (within 7 degrees on the worst axis, where the fit alone is 10 or
more off);
`privacy-reviewer` and `license-auditor` review each slice.

## More Information

Relates to ADR-0006 (the detector), ADR-0007 (the runtime), ADR-0015 (the
style this serves, to be superseded for 마스크 by its own ADR), ADR-0019.
The measurements behind the figures (the conversion, the parity runs, the
comparison with MediaPipe's preprocessing) were made in scratch on
2026-12-04 and are added to `research_notes/` with the first slice.
