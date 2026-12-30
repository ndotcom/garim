---
status: "accepted"
date: 2026-12-11
decision-makers: [maintainer, coordinator]
consulted: [UI lane]
informed: [macOS lane, Windows lane]
---

# The background effect: blur or a picture behind the person, from MediaPipe's landscape Selfie Segmenter converted by Garim, on a thread of its own

> **Accepted by the coordinator under the delegation of 2026-12-02
> (self-approved), on the maintainer's answers of 2026-12-10 and
> 2026-12-11**, quoted with their questions under "The maintainer's
> word". The maintainer has not read this text as a whole. Decisions
> marked **the coordinator's own** were not put to the maintainer as
> questions; they are to be reviewed by the maintainer with this ADR.

## Context and Problem Statement

On 2026-12-10 the maintainer asked for a background effect beside the
release work and, offered a picture in place of the background, a blurred
background, or both, chose both ("둘다"). On 2026-12-11 they made it part
of release 0.1.0. The roadmap plans it (`docs/roadmap.md`, phase 4A;
`reports/가림 캠 필터 공개코드 조사.md`, its part on segmentation); the UI
specification has a 배경 row (그대로 / 흐림 / 이미지) and a background
picker (`docs/ui-spec.md`, 4.4); eleven default pictures (six drawings
and five photographs) are in `assets/backgrounds/`. There is no
segmentation model, no matte type, no compositing and no setting. The
cover policy's sentences were written when a camera pixel outside a
face's region was always sent unchanged. This ADR decides the model, where
it runs, how old a matte may be, what is sent without one, what a fault
of the background model sends, how the effect meets each cover state, and
the sentences of the rules that change with it.

## Decision Drivers

- Invariant 1: a found face is covered whatever the background does; an
  error never shows the raw frame (note of 2026-12-20: a found face with
  the exception of ADR-0004's amendment of 2026-12-20, a candidate first
  seen beside a confirmed face).
- The maintainer's words on the time before the background is separated
  (2026-12-10): "배경분리를 아직 못했을 때 / * 흐림: 전체를 흐리게 /
  * 이미지: 이미지만 보이게".
- The face cover's timing at 720p30: the inference thread has about 2 to
  4 ms left by the budgets; the effect may not take it.
- Invariant 5 and `licensing.md`: only weights Garim may redistribute;
  "the Google Meet segmentation model" is never bundled.
- Invariant 2: the matte says where a person is, never who; two people
  are one matte and are not told apart.
- The purpose paragraph of `privacy-invariants.md`: a cover on a
  non-face, a flicker or a grey flash is a failure as a bare face is; a
  matte that flickers or trails is weighed the same way.

## Considered Options

1. No background effect.
2. MediaPipe's Selfie Segmenter, landscape file (256x144), run on the
   inference thread, every frame or every Nth frame.
3. The same file on a thread of its own.
4. The Selfie Segmenter's general file (256x256).
5. RVM (Robust Video Matting, GPL-3.0).

## Decision Outcome

Chosen option: "3. The landscape Selfie Segmenter on a thread of its
own", because it is the only schedule measured that leaves the face
cover's timing within about a millisecond while giving nearly every frame
a matte of its own.

### 1. The model

- **The file.** `models/selfie_segmenter_landscape/selfie_segmenter_landscape.onnx`,
  Garim's own conversion of Google's published TFLite
  (`storage.googleapis.com/mediapipe-models/image_segmenter/selfie_segmenter_landscape/float16/1/selfie_segmenter_landscape.tflite`,
  250,177 bytes, SHA-256 `490e9ea7…796b8e`): tf2onnx 1.17.0, tensorflow
  2.21.0, onnx 1.22.0, opset 18, the NHWC input kept. Input RGB in
  [0, 1], 144x256; one output channel, already a probability (the last op
  is a sigmoid); 106,449 parameters. One hand repair: tf2onnx cannot
  convert MediaPipe's custom op `Convolution2DTransposeBias`; the
  conversion script maps it to Transpose, `ConvTranspose` with the
  file's own parameters (stride 2, kernel 2x2, no padding) and Transpose,
  refuses any other parameter set and fails if a non-standard node
  remains. No opset repair is needed at opset 18. The script reads
  MediaPipe's generated flatbuffer schema files from the `mediapipe`
  1.3.0 wheel; the model card says so, with the wheel's version, and
  records those two files' provenance and licence.
- **Reproducibility**, as ADR-0024's: two runs give the same graph and
  weights and different generated names; `MANIFEST.toml` pins the
  committed file's SHA-256; the canonical form has one hash across four
  conversions (`39cb26e7…dafd91`). The file measured below is one such
  conversion, 450,132 bytes, SHA-256 `9c97cbbb…d76fde`.
- **Equivalence** with the TFLite file (ONNX Runtime 1.31.0 against
  TFLite XNNPACK, one thread each): on 100 frames of ten ordinary clips,
  the largest difference 7.15e-05, and no pixel's decision at 0.5
  differs; on 100 random tensors 2.40e-06 (they give an almost empty
  mask and test little).
- **Licence.** Google's model card "Model Card MediaPipe Selfie
  Segmentation" (May 6, 2021; read at
  `storage.googleapis.com/mediapipe-assets/`, SHA-256 `ef2e8d35…dade60`)
  says "LICENSED UNDER Apache License, Version 2.0" and covers the
  general and the landscape model. The folder holds `LICENSE` (MediaPipe's
  root LICENSE at `bc2d6a3f`, unmodified), `MODEL_CARD.md` and the model;
  no NOTICE (upstream has none). The conversion script is kept in
  `research_notes/selfie-segmenter-conversion/`, as the landmark model's
  is: a model's folder holds only the files its manifest entry declares. The MANIFEST entry
  carries the hash; `THIRD_PARTY.md` and the licence bundle gain the
  model. `license-auditor` reviews the slice that adds it
  (`licensing.md`).
- **The lineage, and why the exclusion does not reach this file.** The
  landscape file's flatbuffer description is
  `keras2tflite_meet_1655.tflite.generated`, and MediaPipe's own
  documentation said "a variant of the landscape model is powering Google
  Meet" (`docs/solutions/selfie_segmentation.md`, google-ai-edge/mediapipe
  4dc4b19, lines 46-48). The excluded files are Meet's own:
  `segm_full_v679` and `segm_lite_v681`, taken from Meet's web bundle and
  never published by MediaPipe as downloads. Their card, "Meet
  Segmentation", said "Apache License, Version 2.0" on October 12, 2020
  and "Google Terms of Service" on January 21, 2021 (both versions read;
  only the licence line and the date differ). The landscape Selfie file
  is another file of the same line: same authors, same architecture
  sentence, build strings that cross (the Meet file's build string, `selfiesegmentation_web`, is known from
  a quotation in Volcomix/virtual-background's issue 2, not from a file
  Garim read; this file's is `meet_1655`), but 106,449
  parameters against "about 193K" (Google's blog), 250,177 bytes against
  407,248, one sigmoid channel against a two-channel softmax; and its own
  card, dated May 6, 2021, three and a half months after the Meet card
  changed, says Apache-2.0. The Meet files themselves were not
  downloaded or compared; their sizes are from directory listings.
  Jitsi Meet made the same distinction for the same reason: commit
  `09441c26` (2022-01-06, from PR #9867, "so that the license is no
  longer out of date") removed `segm_full_v679.tflite` and
  `segm_lite_v681.tflite` and added `selfie_segmentation_landscape.tflite`.
  obs-backgroundremoval and Live Background Removal Lite (both
  GPL-3.0-or-later) ship the Selfie Segmenter as Apache-2.0. Not
  established: whether the network Meet runs today is this file; any
  Google statement on the relation. **The maintainer decided** to bundle
  the file, reading the exclusion as the Meet files under Google's Terms
  of Service (2026-12-11, "3. 응", below); `licensing.md` names those
  files from now on (section 8).

### 2. The thread

- **The maintainer's decision** (2026-12-11, "3. 응", below): the
  background model runs on a thread of its own.
- A fourth loop thread runs the model. The inference thread downscales
  each frame into a buffer made once and posts it to a one-slot mailbox
  in which the newest input replaces a waiting one (`rust.md`'s bounded
  hand-off). Nothing is allocated per frame on either side outside
  `ort`'s run; the mailbox's three input buffers, the matte store's four
  mattes and the output thread's one copy are made when the loop starts.
  No lock is held across a run or a cover.
- The thread is raised by the one approved scheduling call, as the
  inference thread is (no new `unsafe`, no new exception). **The
  coordinator's own:** it is started with the loop always and parks on
  its mailbox; under 그대로 nothing is posted to it and no segmenter is
  built (no model loaded, no run).
- **Shut-down, the coordinator's own:** the stop reaches the thread
  through the loop's own stop request; the inference and matte threads
  are awaited together, to one deadline; a thread still inside a run at
  the deadline is left, as `Pipeline::shut_down` already leaves a hung
  detection. A left thread owns its session, its buffers and its
  mailbox, writes only its own loop's shared state, which no later loop
  reads, and anything it still makes is rejected by the capture
  generation's check. It keeps its ONNX Runtime session until the
  process ends (a stated limit). Precedent, where projects disagree:
  wait a bounded time, then leave the thread: Tokio's
  `Runtime::shutdown_timeout` (work that did not stop in time and
  threads running it "are leaked", `runtime.rs:36-50`, tokio 1.54.1)
  and crosvm's `BlockingPool::shutdown` (`recv_timeout` to a deadline,
  then the rest "will just be detached",
  `cros_async/src/blocking/pool.rs:283-316`, e5a8742); Chromium's
  `CONTINUE_ON_SHUTDOWN` does not join a running worker and warns that
  it can touch globals being torn down (`base/task/task_traits.h:74-103`,
  2bf50cf). Block: OBS core (`pthread_join`, `libobs/obs.c:745-746`,
  069b13f), Tokio's `Drop`. Kill: OBS's Windows game-capture hook
  (`TerminateThread` after 500 ms, `graphics-hook.c:764-775`). Rust's
  standard library cannot kill a thread. ONNX Runtime's terminate flag
  is checked only between kernels (`stream_execution_context.cc:234-243`,
  e332cb3), so it cannot end a call stuck inside one, and `ort`
  2.0.0-rc.15's run options are `Sync` only with no selected outputs
  (`run_options.rs:206-210`), which Garim's pre-allocated outputs are
  not. Garim follows crosvm and Tokio's `shutdown_timeout`: blocking
  would hang the user's quit on a call Garim cannot end, and killing is
  not available in safe Rust; Chromium's risk is met by the left thread
  reaching nothing a later loop reads. Not found: a Rust video or audio
  application doing exactly this (code searches listed in the research
  note; libraries not read one by one).
- Precedent for the thread itself, where projects disagree: backscrub
  runs inference on its own thread with a latest-frame mailbox that never
  waits (`app/deepseg.cc:158-285`, c003ad7); Jitsi (a Web Worker awaited
  for the frames it infers) and Cap (a thread the caller blocks on) use a
  thread but wait for it; obs-backgroundremoval and Live Background
  Removal Lite run on OBS's render thread, LiveKit's processor on the
  page's main thread, ZoomIt on its capture thread. Garim follows
  backscrub because its own measurement separates the options (below).
- `PersonSignal` stays `Unknown`: the matte was measured unfit to say
  that nobody is there (2026-12-04).

### 3. A matte's age bound

- A matte is used for a frame only when it was run on that frame or on
  one at most `MATTE_AGE_BOUND` frames earlier in the capture sequence,
  of the same capture generation; otherwise the frame has no matte
  (item 4). **The bound's value, one frame, is the maintainer's** (2026-12-11,
  "전부 응", to a question that said "older than the previous frame's").
  A smaller bound is a look decision of the coordinator's, measured and
  reported; a larger one goes to the maintainer. The check
  is in `garim-core`, where a mask's pose is filtered to its own frame.
- **The maintainer's decision** (2026-12-11, "전부 응", below): a frame
  whose only matte is older than the bound is treated as having no matte.
- The late-frame rule gains one sentence and loses none: a matte is not
  part of the cover plan; a frame sent late is composed with the newest
  matte inside the bound counted from that frame's own capture, or with
  none.
- Precedent: Garim's own choice against the majority. Jitsi (stride 2 on
  the CPU), ZoomIt (every 3rd or 6th frame), Live Background Removal Lite
  (motion-gated), openeffects (every 2nd frame) and backscrub reuse a
  mask with no age bound; Cap bounds it (`max_mask_age`, 750 ms on its
  Linux recording path only, `linux_camera.rs:292`, 564e4d6);
  MediaPipe's graphs never pair a frame with an older mask (they drop
  frames, `selfie_segmentation_cpu.pbtxt:9-27`, aaf5bf0). Reason: an old
  outline shows the room where the person was.

### 4. With no matte

- **The maintainer's words** (2026-12-10, below) and **decision**
  (2026-12-11, "전부 응"): whenever no matte inside the bound exists
  (after every start, wake, device switch and switching the effect on; a
  frame the matte thread missed; a fault of the background model, item
  5): under 흐림 the whole frame is blurred and the face covers are drawn
  over it; under 이미지 the picture alone is sent, with no camera pixel
  and no cover. The whole-frame covers of `FaceNotFound`, the freeze and
  the neutral frame are unchanged.
- How long the first of these lasts after a start (the session's build
  and the first run) is not measured; it is measured with the pipeline's
  slice. The user sees the picture alone, or the blur, and then the
  person appears.
- **The coordinator's own:** the window's status strip does not change
  for a gap without a matte shorter than one second of capture time; it
  changes when no matte has applied for longer, when the stage is
  closed, and when the model is unavailable (item 5). While no matte
  applies, the window prefers those lines over "얼굴을 못 찾아서 화면을
  흐리게 했어요" and "얼굴을 못 찾아서 화면이 그대로 나가고 있어요"; the UI
  lane words them. Under "show as is" the strip returns to its
  show-as-is line from the first frame sent with a bare face (the rule
  requires that line while a bare face is sent).
- Precedent, start-up: Live Background Removal Lite starts from a zeroed
  mask, so its first frames show no person rather than the room
  (`RenderingContext.cpp:44-53, 176-188`, a748da9: the same choice);
  Jitsi, LiveKit and openeffects send the raw frame until a first mask;
  obs-backgroundremoval, Cap and ZoomIt infer the first frame
  synchronously; backscrub uses an uninitialised mask; Linux Fake
  Background Webcam sends a black frame until its first composed frame.
  A failed or missing result later: obs-backgroundremoval today
  (`MPLSPipeline.cpp:109-116`, 713d236) and Lite draw nothing rather than
  the unfiltered picture; Jitsi (up to 30 failures, then the raw frame),
  Cap and openeffects keep the last mask (Cap's preview shows unblurred
  frames on a processor error); LiveKit drops the frame; backscrub exits;
  ZoomIt sends the raw frame.

### 5. A fault of the background model

- **The maintainer's decision** (2026-12-11, "전부 응", below): a fault
  of the background model alone is not an `Err` on the hot path in the
  sense of the `Neutral` paragraph; the frame is drawn as having no matte
  (item 4) and the window says why. The face models' faults keep the
  neutral frame, and so does an error of the compositor (it is a cover
  `Err`).
- A fault is a run that returns an error, a run that has not answered
  within one second, or a panic on the matte thread, caught at the
  thread's boundary (the first two by the maintainer's "전부 응"; the
  panic by their answer of the same day, asked separately: "그림만",
  below). Each counts as a failure of the stage. The loop reads no clock, so the second is one second of
  capture time: the run is declared hung when the inference thread posts
  a frame captured at least `HOLD_BOUND` (one second,
  `crates/garim-app/src/pipeline/mod.rs`) after the frame under the run.
  With no frames arriving there is nothing to composite either. With the
  bound of item 3 a hung run already leaves every frame after the next
  without a matte; the declaration changes the status line.
- The stage's fault rule is the landmark stage's: three counted failures
  close it (`GIVE_UP_AFTER`); every run error and every panic counts;
  the count is forgiven after 30 seconds of capture time and 10 good
  runs, applied at the next failure; an error that cannot be retried (a
  model that cannot be loaded) closes it at once. A run declared hung
  closes the stage until that run returns, since its thread cannot be rebuilt in that loop; the
  next loop starts a new thread. A run declared hung that later returns
  (a run in flight across a sleep or a stall of the system) reopens the
  stage; its own matte is discarded by the bound. Switching the effect
  off clears every matte and the smoothing state and reopens a stage
  closed by counted failures, but not one closed as hung, which reopens only when its run returns or
  when the next loop starts its thread. The inference
  thread, which sees the setting on every frame, drives the clearing.
- A poisoned lock in the matte store or the mailbox gives no matte,
  never an `Err`.
- **A missing or damaged model file** is not a fault of a run: the
  window refuses 흐림 and 이미지 with a sentence saying why; when one of
  them was already saved and the file is missing or fails its hash at
  start, the output is item 4 and the window says so, until the user
  chooses 그대로 or repairs the installation. No neutral frame is sent for
  it (ADR-0019's amendment, section 8).
- **The coordinator's own:** when the chosen picture cannot be decoded,
  이미지 uses the solid background colour (the mask's colour); the window
  does not refuse 이미지 for it. (When this was written the whole-frame
  picture cover fell back the same way; since 2026-12-14 that cover is a
  solid black frame and takes no picture, ADR-0004's amendment of that
  day; this backdrop keeps the mask's colour.)

### 6. The states

The effect is applied to the camera picture before the cover wherever the
camera picture is shown; the face covers are drawn last.

| State | 흐림, with a matte | 흐림, no matte | 이미지, with a matte | 이미지, no matte |
| --- | --- | --- | --- | --- |
| `Covered`, `Holding` | person over the blurred camera; covers over it | whole frame blurred; covers over it | person over the picture; covers over it | the picture alone; no cover |
| `FaceNotFound`, strong blur | the whole frame blurred | the whole frame blurred | the blurred camera over the picture | the picture alone |
| `FaceNotFound`, whole-frame cover | unchanged | unchanged | unchanged | unchanged |
| `FaceNotFound`, freeze | a kept frame or the solid cover | same | same | same |
| `FaceNotFound`, show as is | the person bare over the blurred camera | the whole frame blurred | the person bare over the picture | the picture alone |
| `NoPerson` (not reached while `PersonSignal` is `Unknown`) | as show as is | as show as is | as show as is | as show as is |
| `Neutral` | neutral | neutral | neutral | neutral |

Under 그대로 everything is as before.

- **A face's blur samples the composite: the coordinator's own.** Under
  이미지 no room pixel then shows, blurred, inside a face's region. Known
  look, judged on the clips: the region's edge takes up the picture's
  colour, and under 흐림 the region is a blur of a blur. Precedent: no
  project was found that combines a replaced background with a face blur
  and documents the order (searches in the research note). The general
  convention is a filter chain in which a later filter samples the
  earlier ones' output: OBS renders each filter's target, "the next
  source in the filter chain" (`docs/sphinx/reference-sources.rst:1740-1747`;
  `libobs/obs-source.c:3156-3158, 4468-4472`, 069b13f), and
  royshil/obs-detect's blur copies and blurs the texture rendered from
  that target (`src/obs-utils/obs-utils.cpp:22-44, 71-75`, a4f4928), so
  placed after obs-backgroundremoval it blurs the composited picture. In
  OBS the user orders the filters; Garim fixes the order.
- **`FaceNotFound` with the strong blur: the maintainer's decision**
  (2026-12-11, "전부 응"): the camera picture is strongly blurred first
  and then composited under the matte over the chosen background. An
  empty room shows the picture or the blurred background, a person whose
  face is not found is a blurred figure, and only blurred camera pixels
  are written.
- **"Show as is"** with the effect on: the person bare over the
  background, which is that setting's meaning; the status line says so
  as today.
- **Kept frames: the coordinator's own.** A live frame drawn without a
  matte under 흐림 or 이미지 is never kept for the freeze or the standing
  picture, and a stand asked after it does not stand on a frame kept
  before it (the rule's own words then hold: "the picture is live again
  with that face blurred"). [2026-12-21: or, after the mask hold's first
  mask, with that face as the frame shows it (ADR-0004's amendment of
  2026-12-21). (Entered by the coordinator; wording to be reviewed by
  the maintainer.)] Changing 배경 rebuilds the cover, which drops
  every kept frame; a freeze then sends the solid cover and the status
  says so. Without this, a frame showing the raw room could stand for up
  to 11 seconds, or be frozen for 60, after the user chose to hide it.
  The policy's record of since when a face was shown masked counts a
  frame of the picture alone as shown masked; this is safe because such
  a frame is never kept and stops a stand.
- A face the matte misses (a second person behind) keeps its cover, over
  the picture. Two people are one matte; nothing is told apart. A face
  outside the matte is never rejected for it.

### 7. The look

- The smallest chain first. On the matte thread, at the model's
  resolution: one temporal weight; then `smoothstep(0.10, 0.50)`. On the
  output thread: bilinear upsampling and the blend. The blend is exact at
  the ends, so a pixel the matte gives wholly to the background takes no
  camera value under 이미지. A guided filter of the kept matte against
  the new frame (Lite, Cap and openeffects use one) is the first
  refinement measured.
- **The temporal weight, the coordinator's own:**
  `s = (1 - w) * p + w * s_prev` with `w = 0.75^(dt / T)`, where `dt`
  is the capture time between this input and the previous run's input
  and `T` is one thirtieth of a second. At 30 frames a second with no gap
  it is a weight of 0.25 for the new matte; over a gap it is what that
  many steady steps would leave, and it is the one continuous extension
  of the per-frame weight (`w(a + b) = w(a) w(b)`). Counting time and
  not frames keeps the trail the same length in milliseconds at any
  camera rate: at 5 frames a second a per-frame weight would show the
  room at 0.9 or more for about 600 ms behind a movement. `dt = 0`
  leaves the state unchanged and makes no new matte. Hard resets: a new
  capture generation, a fault, the effect switched off, a `dt` that is
  negative or not finite. A gap in the sequence alone does not reset.
  Precedent, where projects disagree: the weight 0.25 per frame is
  Jitsi's (`DEFAULT_TEMPORAL_BLEND_RATIO = 0.75`, applied at the mask's
  resolution) and Lite's (applied to its guided filter's output);
  openeffects uses 0.5, ZoomIt 0.6, LiveKit 0.15 to 0.9 and Cap 0.18 to
  0.90 by motion; neither Jitsi nor Lite weights by the gap (they run at
  a fixed cadence). Weighting a smoothing by the time between samples is
  what Garim's own one-euro filter does after MediaPipe's
  (`crates/garim-core/src/one_euro.rs`, `alpha = 1 / (1 + tau / step)`),
  in another form (a rational weight; here an exponential, which is what
  repeated steps of the per-frame average amount to). Garim's own choice
  where they differ, because its matte thread can be starved and its
  cameras differ in rate.
- **The smoothstep before upsampling, the coordinator's own.** The bounds
  0.10 to 0.50 are Jitsi's (jitsi-meet c98d569). Jitsi applies its
  smoothstep per output pixel after linear sampling and after a snap
  toward the raw mask at strong camera edges (`WebGLCompositor.ts:69-71,
  135-136`); Garim applies it once at the model's resolution (36,864
  values on the matte thread instead of 921,600 on the output thread),
  for cost. The variant after upsampling, by a lookup table, is measured
  against it, and the look on the clips decides.
- **The picture** is cover-fitted (Jitsi, LiveKit and Volcomix do so,
  and obs-backgroundremoval's image mode, which draws the picture alone;
  backscrub stretches it, and Linux Fake Background Webcam stretches by
  default and cover-fits with its crop flag) and is not mirrored
  (Garim's own rule). The fit is made once per loop.
- **The compositor's cost: the coordinator's own** that no budget figure
  is assumed. A plain scalar blend over a full-frame blur measured 8.7 to
  9.0 ms median a frame on the output thread on the M1, quiet (item
  "Numbers"). The compositor's candidates (a full-size background then
  one blend loop; the same with spans of pure camera or pure background
  copied; for 흐림, the small blurred plane upsampled inside the pass)
  are measured with criterion and in the pipeline; they must give
  byte-identical output; the simplest is taken unless a simpler-or-equal
  candidate is beaten by more than the difference between two base runs;
  its budget is set as `BUDGETS.md` sets budgets.
- The looks on the ten ordinary clips and the two-faces clip are judged
  for edge flicker, the trail behind motion, room shown at the edge under
  이미지, the matte cutting into a face, the halo under 흐림, and 4:3 and
  portrait sources. A change of the weight or the bounds after them is a
  look decision of the coordinator's, measured and reported.

### 8. Sentences of rules and contracts that change

Each changes in the pull request that makes it true, except
`licensing.md`'s naming of the excluded Meet files, which is true now and
changes with this ADR.

**`licensing.md`, now.** In "Never bundle", "the Google Meet segmentation
model (no redistribution licence)" becomes "the Google Meet segmentation
models under Google's Terms of Service (any file taken from Meet's web
bundle, such as `segm_full_v679`, `segm_lite_v681` and `segm_lite_v509`;
no redistribution licence; ADR-0028)".

**`licensing.md`, with the model's slice.** "Bundled in phases 0 to 2:
YuNet only (MIT model / Apache-2.0 zoo; ADR-0006)." becomes "Bundled:
YuNet (MIT model / Apache-2.0 zoo; ADR-0006), the Face Landmarker
(ADR-0024) and the Selfie Segmenter's landscape file (Garim's own
conversion, ADR-0028)."; the sentence after it, "Planned for phase 4 ...",
loses the Face Landmarker and the Selfie Segmenter, which are then
bundled.

**`CLAUDE.md`, invariant 5, with the model's slice.** "the Google Meet
segmentation model" becomes "the Google Meet segmentation models under
Google's Terms of Service (any file taken from Meet's web bundle, such as
`segm_full_v679`, `segm_lite_v681` and `segm_lite_v509`)"; and
"Apache-2.0 MediaPipe assets (with NOTICE)" becomes "Apache-2.0 MediaPipe
assets (the Face Landmarker and the Selfie Segmenter's landscape file;
with NOTICE where upstream has one)": neither file has a NOTICE upstream,
so the earlier words were not true of what is bundled.

**`CLAUDE.md`, invariant 1, with the pipeline's slice.** A sentence of its
own after the face-lost sentence ("... or show as is."): "With a
background effect on (ADR-0028) the camera picture is composited over a
blurred background or a picture before the covers are drawn; while the
background cannot be separated the whole frame is blurred or the picture
alone is sent, and a fault of the background model alone does the same,
never the raw frame."

**`privacy-invariants.md`, with the pipeline's slice.**
- `FaceNotFound`: "a person is still segmented after the grace period"
  becomes "no face is detected or held after the grace period and the
  person signal does not say nobody is there (`Unknown` today)".
- `NoPerson`: "the scene passes through with the background effect"
  becomes "the scene passes through; with 배경 흐림 or 이미지, composited
  as under "show as is" (not reached until a person detector exists)".
- A new bullet, "Background effect (ADR-0028)": "With 배경 흐림 or 이미지
  the camera picture is composited, before any cover is drawn, under a
  person matte run on that frame or on one at most `MATTE_AGE_BOUND`
  frames earlier of the same capture generation; the matte is smoothed
  over time, so an outline up to about a quarter of a second old still
  weighs in it, falling with its age. The face covers are drawn over the
  composite and a face's blur samples it (the coordinator's decision, to
  be reviewed by the maintainer with ADR-0028). Under `FaceNotFound` with
  the strong blur the camera picture is strongly blurred first and then
  composited under the matte over the chosen background (maintainer,
  2026-12-11: "전부 응"). With no such matte (after a start, a frame whose
  only matte is older, or a fault of the background model) 흐림 blurs the
  whole frame, with the covers over it, and 이미지 sends the picture
  alone, with no camera pixel and no cover; the whole-frame covers, the
  freeze and the neutral frame are unchanged (maintainer, 2026-12-10:
  "배경분리를 아직 못했을 때 / * 흐림: 전체를 흐리게 / * 이미지: 이미지만
  보이게"; 2026-12-11: "전부 응"). A frame drawn without a matte is never
  kept for the freeze or the standing picture, and a stand asked after
  it does not stand on a frame kept before it (the coordinator's
  decision, to be reviewed by the maintainer with ADR-0028)."
- `Neutral`, after "a failed model run is, and sends the neutral frame
  (maintainer, 2026-12-05).": "A fault of the background model alone (an
  error, no answer within one second of capture time, or a panic of its
  own thread) is not
  an `Err` on the hot path in this sense: the frame is drawn as having no
  matte and the window says why (maintainer, 2026-12-11: "전부 응"; for the panic,
  the same day: "그림만"; ADR-0028)."
- The late-frame paragraph, after "a late frame composed under the plan
  made for that same frame.": "A matte is not part of the plan: a late
  frame uses the newest matte within the bound counted from its own
  capture, or none."
- The mandatory-tests bullet gains: "for the background model the second
  case expects the no-matte output and its status (ADR-0028)".
- "No recognition, no templates", a new item: "The background effect
  (ADR-0028) keeps the matte thread's smoothing state, the matte store's
  four mattes, the output thread's one copy and the mailbox's three input
  buffers (camera pictures downscaled to 256x144): bounded, zeroed when
  the effect is switched off and on a new capture generation, freed with
  the loop, never logged, written or compared."

**`engineering.md`, "Design", with the pipeline's slice.** After "a panic
in inference is caught at the thread boundary and becomes a transition to
`Neutral`": "; a panic of the background model's own thread is caught
there too and is a fault of that model: the frame is drawn as having no
matte (ADR-0028; maintainer, 2026-12-11)".

**`rust.md`, concurrency, with the pipeline's slice.** After "one output
thread,": "and one matte thread, started with the loop and fed by the
inference thread through such a mailbox only while 배경 is not 그대로
(ADR-0028),".

**`testing.md`, with the pipeline's slice.** After the two mandatory test
names: "(the background effect: `<feature>_draws_no_matte_output_when_model_errors_or_times_out`
in place of the second, ADR-0028)".

**The `Cover` contract (`crates/garim-core/src/output.rs`), with the
compositor's slice.**
- "the camera picture is copied unchanged over the whole frame only under
  `NoPerson` and `FaceNotFound(ShowAsIs)`" gains "with no background
  effect; with one, its composite instead".
- "Under `Covered` and `Holding` it is copied unchanged only outside the
  regions" becomes "Under `Covered` and `Holding` the picture (the camera
  picture, or its composite) is copied unchanged only outside the
  regions".
- "samples the camera picture only" becomes "samples that picture only".
- "under `FaceNotFound(StrongBlur)` only blurred pixels are written"
  becomes "under `FaceNotFound(StrongBlur)` only blurred camera pixels
  are written, over the background picture under 이미지".

**`CoverInput::mask_pose`'s contract, with the compositor's slice.** "a
cover that gets `None` for a `Mask` region must blur that region" gains
"except in a frame drawn with no camera pixel (이미지 with no matte),
where nothing is drawn over the picture". [2026-12-21: and except under
a plan made with the landmark model's answers after the hold's first
mask, where the region is left as the frame is and reported. (Entered
by the coordinator; wording to be reviewed by the maintainer.)]

**ADR-0019, an amendment with the model's slice.** "The Selfie Segmenter
(landscape) that ADR-0028 adds is found and checked as the detector's and
the landmark model's are: beside them in the installation, at the place
this ADR fixes for models, and refused before use when its hash differs
from the one compiled in from `models/MANIFEST.toml`. Unlike theirs, a
missing or refused background model is not fatal and gives no neutral
frame: the background effect cannot run, the window says so, and a saved
흐림 or 이미지 is drawn as having no matte (ADR-0028). The Windows
packaging and the release archives carry the file from the change that
adds it, since they carry every model of the manifest; the macOS bundle
carries it from the change to its bundle scripts that follows, which is
made before the change that first loads the model. It is built as two
pull requests, as the landmark model was: the one that adds the model's
directory and manifest entry, and the one that adds it to the macOS
bundle scripts and their check. No release tag is cut between the two (a
bundle made in between passes its check without the model, and 흐림 and
이미지 would be refused in it), and a self-check of the background model
at the host's start is added only after the second." (The sentences from
"The Windows packaging" on are the coordinator's own, written when the
model was added; the text first accepted said "The packaging scripts
carry the file from the slice that adds it", which is not what the macOS
bundle scripts do.)

**ADR-0004, its citation of obs-backgroundremoval (the bullet "reuses its
last mask with no age limit ...", at `locaal-ai/obs-backgroundremoval`
4b9a7ee).** It is to be read at its cited commit `4b9a7ee` before this
amendment (the research read the 2023 mirror at `75e90ec`) and kept as a
statement of that 2023 code, and it gains: "The same project, rewritten in 2026, draws
nothing once a run has failed, rather than the unfiltered background
(royshil/obs-backgroundremoval 713d236, `MPLSPipeline.cpp:109-116`)."

**The status strings (the UI lane, with its slice):** the lines shown
while no matte applies, while the stage is closed and while the model is
unavailable.

### 9. The setting and the slices

- One setting, 배경: 그대로 (the default), 흐림, 이미지. The first slice
  offers 흐림 and 이미지 in the row's plain control, 이미지 with the first
  default picture; the picker's grid is the UI lane's next slice;
  **"내 사진" (pictures the user adds; an untrusted file and a parser to
  fuzz) is the slice after that, the coordinator's own.**
- Release 0.1.0 includes the effect (**the maintainer**, 2026-12-11,
  below); the slices merge to main as they close.
- The default is 그대로 on every system. Before the 2018-class laptop is
  measured, the effect is not made a default on Windows or Linux.
- Order, each slice through its own six stages: the model; the types
  (`garim-core`'s matte and its bound, `garim-vision`'s segmenter); the
  compositor, its candidates measured and one chosen before the pipeline
  merges; the pipeline (thread, store, mailbox, status, setting), with
  the end-to-end run and the first frames' duration measured before the
  window's slice; the window; the looks on the clips and on the
  maintainer's camera.
- Not decided here: RVM or any GPU path; a model download; a person
  detector; light wrap.

### The maintainer's word

- 2026-12-10, asked "2. 무엇을 원하시는지: 가: 배경을 그림으로 바꾸기 / 나:
  배경을 흐리게 하기 / 다: 둘 다": "둘다". Both effects.
- 2026-12-10, told the plan's open question of what is shown under 흐림
  or 이미지 while the background cannot be separated, unprompted:
  "배경분리를 아직 못했을 때 / * 흐림: 전체를 흐리게 / * 이미지:
  이미지만 보이게". Item 4.
- 2026-12-11, asked "3. 배경을 따는 모델을 별도의 스레드에서 돌려도 될까요?":
  "3. 응". Item 2.
- 2026-12-11, asked "3. 가로형의 Selfie Segmenter를 번들해도 될까요?",
  with the two readings of the Meet exclusion set side by side (the Meet
  files under Google's Terms of Service; anything of Meet's lineage) and
  the coordinator's reading (the first) stated: "3. 응". Item 1, read as the first reading.
- 2026-12-11, asked three questions, each with a recommendation of yes,
  recorded as: (1) a frame whose only matte is older than the previous
  frame's treated as "아직 못 땄을 때"; (2) with no face found and the
  effect on, the camera picture strongly blurred first and then
  composited under the matte over the chosen background; (3) a fault of
  the background model alone, "(an error; no answer within a second)",
  treated as "아직 못 땄을 때" with the reason shown in the window, instead
  of the neutral frame: "전부 응". Items 3,
  6 and 5.
- 2026-12-11, asked, for a panic of the background thread, "다른 고장처럼
  '전체 흐림 / 그림만'으로 맞출까요? 답이 없으시면 지금대로 중립 화면으로
  갑니다.": "2. 그림만". Read as the phrase asked: a panic is treated as
  the other faults (흐림: the whole frame blurred; 이미지: the picture
  alone). Item 5.
- 2026-12-11, asked whether 0.1.0 ships with the background feature or
  as it is with the feature beside it: "배경기능, KF94 마스크 모델링도
  포함". For this ADR: 0.1.0 includes the background effect. The rest of
  the answer concerns the mask's shape and is not decided here.

### Numbers, and their conditions

All on the Apple M1 (the macOS reference machine). None on the 2018-class
laptop, Windows or Linux.

- **Schedules in the real pipeline** (`replay_measure --matte` at
  e60b18f, release build, 2026-12-10; four clips of 300 frames at
  1280x720 with the face cover's default settings; 383 runs; the tool's
  composite is a plain scalar blend). Quiet (1-minute load 1.74 to 3.96
  at run starts; 41 controls and 5 runs per option per clip), the face
  cover's delivery-to-send against each clip's controls: on a thread of
  its own, median +0.5 to +0.7 ms, p95 +0.5 to +1.1 ms, a matte of age 0
  on every live frame; on the inference thread every frame, median +3.3
  to +3.7 ms (p95 +3.6 to +8.0, the most with two faces); every 2nd
  frame +1.5 to +3.0 ms with half the live frames one frame stale; every
  3rd frame +0.2 to +2.5 ms with p95 +3.1 to +3.5 ms and a third of live
  frames two frames stale. No option sent a frame late. The segmenter's
  run took 3.0 ms mean on its own thread (3.4 to 3.5 on the inference
  thread), single runs up to about 16 ms; the hand-over on the inference
  thread 0.6 ms mean.
- **Under load** (four busy processes, 1-minute load 3.24 to 6.74 at run
  starts, the two-faces clip, 25 controls and three runs an option: a
  thin sample): own thread median -0.4 ms [-0.8, +0.3], p95 +1.1 ms
  [+0.2, +2.8]; 97.6 % of live frames with a matte of age 0, 2.2 % of age
  1, 0.2 % with none; the run took 8.0 ms mean.
- **Voided runs.** The procedure's rule for voiding a run by its
  neighbouring controls, with the calibration's spread (0.30 ms median),
  voids 57 of 160 quiet option runs and 23 of 24 under load; the machine's
  ordinary drift is wider than that calibration, so the rule cannot be
  met there as written. The tables use all valid runs; leaving the voided
  out moves every quiet difference by at most 0.4 ms (median) and 1.9 ms
  (p95); under load no own-thread run survives the rule.
- **The plain composite** cost 8.7 to 9.0 ms median (p95 9.1 to 9.5) a
  frame on the output thread quiet, and 9.6 to 10.5 ms median (p95 17 to
  19) under load.
- **The candidates alone** (ONNX Runtime CPU, 720p frames of one clip,
  load 5 to 7): landscape Selfie 3.03 ms median on one thread; general
  Selfie 5.27; PP-HumanSegV2-Lite 9.08 (3.28 through the CoreML
  provider); RVM 170 ms on one thread and 84 on four; the multiclass
  Selfie 124; MODNet 858. Garim's own conversions (load about 3.3):
  landscape 2.83 ms, general 5.33 ms, one thread.

### Stated limits

- A wrong matte shows parts of the room. The effect cannot promise that
  no room pixel is ever shown.
- Behind a moving edge the room shows at 0.9 opacity or more for about a
  tenth of a second (three frames at 30 fps) and is gone by about a
  quarter of a second (with a weight of 0.25 a pixel the person left
  reads s = 0.75, 0.56, 0.42, 0.32, 0.18, 0.10 after 1, 2, 3, 4, 6, 8
  frames, which the smoothstep makes 1, 1, 0.90, 0.56, 0.10, about 0).
  The bound limits which matte is used, not what the smoothing
  remembers.
- Under 이미지 the user vanishes for any frame with no usable matte (0.2 %
  of live frames in the load step; after every start).
- While no matte applies no frame is kept, so the health-mask style's
  standing picture does not stand then: a face whose mask cannot be
  trusted is blurred live instead. [2026-12-21: after the hold's first
  mask it is drawn live with nothing over it: under 흐림 inside the
  whole-frame blur, under 이미지 not at all (the picture alone). (Entered
  by the coordinator; wording to be reviewed by the maintainer.)]
- A thread left inside a hung run keeps its ONNX Runtime session until
  the process ends: one per loop restart.
- Hair is not matted strand by strand.
- An empty room is `FaceNotFound`, not `NoPerson`, until a person
  detector exists.
- Every measurement is the M1's. The load step's sample is thin (three
  runs an option) and its runs are void by the procedure's own rule.

### Consequences

- Good, because the face cover's timing is unchanged within about a
  millisecond on the machine measured, and nearly every frame has a matte
  from itself; one runtime stays; the file is one Garim made and can
  remake.
- Bad, because a fourth loop thread and a hand-over (0.6 ms mean on the
  inference thread); a matte can be absent for a frame under load; the
  plain composite measured (8.7 to 9.0 ms) does not fit beside a close
  face on the output thread, so the product's compositor has to be
  cheaper, by how much being measured; the limits above; a third kind of state across frames.
- License consequence: one more Apache-2.0 model in `models/` with its
  `LICENSE` and model card; `THIRD_PARTY.md` and the licence bundle gain
  its entry; the Meet files are named in the never-bundle list.

### Confirmation

- The model's directory passes the licence check in CI;
  `license-auditor` reviews the model's slice; `privacy-reviewer`
  reviews every slice.
- Tests: `background_follows_cover_policy_when_model_returns_nothing`
  (an empty matte: the background fills the frame) and
  `background_draws_no_matte_output_when_model_errors_or_times_out`
  (with a fake segmenter that errs and one that never answers);
  `a_detector_error_with_the_background_on_sends_the_neutral_frame`;
  `a_compositor_error_sends_the_neutral_frame`;
  `a_matte_older_than_the_bound_is_absent`;
  `no_camera_pixel_under_image_without_a_matte`;
  `covers_are_drawn_over_the_composite`;
  `a_frame_drawn_without_a_matte_is_never_kept`;
  `a_no_matte_live_frame_stops_a_stand_on_an_older_kept_frame`;
  `a_kept_frame_from_another_background_setting_is_dropped`;
  `a_matte_thread_panic_is_a_segmenter_fault`;
  `a_hung_matte_run_is_declared_at_the_bound_and_a_stop_returns`;
  `a_hung_run_that_returns_reopens_the_stage`;
  `the_strip_says_show_as_is_from_the_first_bare_frame`;
  `a_left_matte_thread_writes_nothing_the_new_loop_reads`;
  `a_matte_is_not_evicted_before_its_frame_is_composed`;
  `a_late_frame_whose_matte_was_evicted_has_no_matte`;
  `a_late_frame_uses_its_own_frames_matte`;
  `a_poisoned_matte_store_gives_no_matte`;
  `a_matte_run_before_a_clear_is_not_stored`;
  `the_smoothing_weight_decays_with_the_gap`;
  `a_starved_matte_thread_does_not_show_an_old_outline`;
  `a_missing_segmenter_model_refuses_the_setting_and_gives_item_4_at_start`;
  `the_status_matches_the_output_without_a_matte`;
  `the_segmenter_does_not_run_under_plain`;
  `strong_blur_face_lost_under_image_composites_the_blurred_camera`;
  `show_as_is_under_image_is_the_person_over_the_picture`;
  `composite_candidates_are_byte_identical`; the allocation test's rows
  for the segmenter and the compositor; a test that the compiled hash
  equals the manifest's and the file's.
- Measurements: `replay_measure` with the product's compositor before
  and after, by the same procedure; the first frames' duration after a
  start; the looks on the clips and on the maintainer's camera.

### Corrections, 2026-12-11

**The coordinator's own**, decided on 2026-12-11 while the pipeline was
designed. The sentences they correct are left above as accepted.

1. **Item 4, the status strip under "show as is".** It said: "While no
   matte applies, the window prefers those lines over "얼굴을 못 찾아서
   화면을 흐리게 했어요" and "얼굴을 못 찾아서 화면이 그대로 나가고
   있어요"; the UI lane words them." and "Under "show as is" the strip
   returns to its show-as-is line from the first frame sent with a bare
   face (the rule requires that line while a bare face is sent)." In
   their place: the show-as-is line stays keyed on the published policy
   and ranks above the lines for no matte. While no matte applies under
   "show as is", it therefore overstates: it says a bare face is sent
   when the whole frame is blurred or the picture alone is sent. That is
   the declared safe side; the line never understates.
2. **Item 4, the one second.** "No matte has applied for longer" than
   one second is true when, with the effect on, no frame has had a matte
   available for longer than one second of capture time, whatever was
   sent in between. A matte is available for a frame when a matte usable
   for that frame was offered to the compose and the frame is not
   neutral. A held frame or a whole-frame cover sent over a working
   segmenter does not make it true. The second is counted again from a
   loop's first frame, from the switch-on of the effect and from the
   first frame of a new capture generation.
3. **Item 2, where the frame is handed over.** The inference thread
   hands the frame to the matte thread after the frame's size check and
   before detection; the measurements under "Numbers" were made so. No
   sentence above says otherwise; item 2 names no order.
4. **Item 5, a build.** Item 5 counts a run that has not answered within
   one second as a failure of the stage. A build of the segmenter that
   does not answer within the same bound counts as one too.
5. **Section 8, the zeroing of the stage's buffers.** Its words for
   `privacy-invariants.md` were "bounded, zeroed when the effect is
   switched off and on a new capture generation, freed with the loop".
   The rule says less, and only what the pipeline does: "bounded, zeroed
   when the effect is switched off (the output's copy at that thread's
   next attempt to send, as on a new generation), freed with the loop (a
   matte thread left behind keeps its own until its step returns or the
   process ends; an inference thread left behind inside a step that does not return (a detection, a landmark run or the building of a model's session) keeps what it was working with until that step returns or the process ends: the frame it was given, its input buffers, its records of the faces it was tracking (the tracker's and the policy's, and the landmark stage's per-face state), and the stopped loop's settings and status; its camera mailbox can hold one newer frame, replaced by the newest while the camera still runs; none of it is sent, logged or written (maintainer, 2026-12-31: "전부 권고대로"; issue #1116)), never logged, written or compared. On the first frame of a new capture generation
   the store, the waiting input and the inference thread's input are
   zeroed at once; the output's copy at that thread's next attempt to
   send; the matte thread's input, smoothing state, probabilities and
   working matte when that thread next waits, after a step in flight
   returns. Under 그대로, once the matte thread has taken the switch-off
   (at once when it is idle; when its step returns when one is in
   flight), no background model is loaded and none of these buffers
   holds a camera picture. A step that never returns keeps the model and
   its one input for the rest of the loop, and a matte thread left
   behind when a loop stops keeps them until its step returns or the process ends."
6. **Item 5, when a run has not answered.** It said: "The loop reads no
   clock, so the second is one second of capture time: the run is
   declared hung when the inference thread posts a frame captured at
   least `HOLD_BOUND` (one second, `crates/garim-app/src/pipeline/mod.rs`)
   after the frame under the run." What is built is narrower, as the rule
   says: the second is counted while frames keep arriving, from the later
   of the step's start and the first frame after a switch-on of the
   effect, a gap in capture or a new capture generation. A pause in
   capture or a switch does not by itself make a run unanswered.
7. **Section 8, two more clauses of the same sentence** (found by the
   privacy review of the pipeline's slice). At the switch-off the output
   thread's copy is zeroed at that thread's next attempt to send, as on
   a new generation, not at the switch itself; and an inference thread
   left behind at a stop inside a detection that does not return keeps
   its own input buffer, as it already keeps the frame it is detecting.
   Neither holds anything the thread did not hold before; the rule's
   sentence names both.
8. **The test named under the pipeline's slice.** The test
   `a_missing_segmenter_model_refuses_the_setting_and_gives_item_4_at_start`,
   named under the pipeline's slice, is two tests in two slices: that a
   segmenter model which cannot be built gives item 4's output and the
   status "cannot run", never the neutral frame, exists since the
   pipeline's wiring as
   `a_missing_segmenter_model_gives_item_4_and_the_status`
   (`crates/garim-app/tests/pipeline_background.rs`); that the window
   refuses 흐림 and 이미지 when the model is missing or fails its hash at
   start moves, with `has_segmenter`, to the window's slice, because
   nothing before the window's row can choose or refuse the setting.
9. **Section 9, "the end-to-end run and the first frames' duration
   measured before the window's slice": measured, with these limits**
   (the UI lane, 2026-12-11; a release build of `replay_measure` at
   130b63c on the development Mac (Apple M1); four ordinary clips, the
   first 600 frames of each; the effect off, 흐림, 이미지; paced; the
   product's matte thread and the real model). All twelve runs valid, no
   frame late or dropped; sends per second unchanged by the effect (30.02
   to 30.06; 25.05 to 25.06 on the 25 fps clip); the gap between sends 33.3
   ms at the median, its 95th percentile moving by -0.2 to +1.2 ms. THE
   FIRST MATTE: in all eight runs with the effect, the first composed
   frame has none and the second has (18 to 31 ms later). The segmenter's
   run on its thread: 3.2 to 3.6 ms at the median, 5.9 to 16.9 ms at most.
   NOT measured: the effect's cost per frame in milliseconds (the tool
   prints no per-stage time; the benches remain the per-stage figures,
   and `segment_input/720p` stays provisional); which frame a send shows
   under the effect (the composite paints over the tool's corner tags); a
   COLD start's first matte (the model file was in the file cache;
   emptying it needs a password or a restart of the Mac: taken at the
   Mac's next restart); whole clips; any machine but the M1. One run lost
   2 of 600 frames before the detector (read as load; not shown). The
   coordinator takes this as enough for the window's slice to proceed;
   the per-stage time is a condition for any statement of the effect's
   cost per frame and for making the effect a default anywhere.
10. **Item 5 and the window hidden** (the coordinator's own). With the
    window hidden the tray is the status line (one of four glyphs and the
    row's sentence). The window's slice makes the tray read the
    background's status as well: a frame sent without a matte carries the
    row's sentence in the tray too, and under 이미지 that sentence says
    the picture alone is being sent. No notification is added. Between
    the settings key's merge and the window's slice, the effect is
    reachable only by a hand-edited settings file, and neither the window
    nor the tray says that a frame went out without a matte; no release
    tag is cut in that state (`docs/release.md`, "Before a tag").
11. **Item 4 under "show as is": the window over-warns** (found by the
    red team of the window's status slice; the coordinator's decision).
    Under "show as is" with the effect on and no matte, no bare face is
    sent: the composite draws only the backdrop (the whole-frame blur
    under 흐림, the picture or the solid colour under 이미지). Item 4 says
    the window then prefers the background's lines over the "shown as is"
    line. That is NOT built: `Status` does not carry the effect a frame
    was drawn under, and inferring it has exceptions (an earlier loop's
    last published frame shown for a new loop; a switch while the driver
    refuses frames). So every bare-face row, its warning and the camera
    glyph stay exactly as they are, and in that state the window and the
    tray say that a bare face goes out when a blur or the picture does.
    Over-warning is the safe side of the rule that a bare face is never
    sent without the status saying so (note of 2026-12-20: the rule that
    a bare face sent by a setting is never sent without the status saying
    so (the candidate rule's, ADR-0004's amendment of 2026-12-20, are not
    said)). The exact row needs a status field
    saying the frame was drawn under the effect with no matte: a change
    to the pipeline, its own slice, not planned for 0.1.0.
12. **Section 9, how the default pictures ship: compiled in** (decided
    in the plan of the picker's first slice, #680, 2026-12-12; the
    coordinator agreed; wording to be reviewed by the maintainer).
    Neither this ADR nor ADR-0015 said whether the default pictures are
    compiled into the binary or read from the installation. They are
    compiled in: they are the program's own content, and so there is no
    "picture file missing" state; the user's own pictures, a later
    slice, are files in the configuration directory. Precedents, read at
    source by the UI lane's research on 2026-12-12 and listed with links
    in #680 (not opened again by the coordinator): Webcamoid compiles in
    its bundled masks and default background
    (`libAvKys/Plugins/FaceDetect/masks.qrc`, tag 9.1.1), Zed its assets
    in release builds (`crates/assets/src/assets.rs`), Alacritty its
    icon; OBS compiles in its interface icons (`frontend/forms/obs.qrc`)
    and ships themes as files so users can replace them; Jitsi and
    backscrub ship backgrounds as files. They differ along one line: a
    program's own content is compiled in, content users replace is
    files. Measured (release, Apple M1, one build each): the binary grew
    from 19,601,280 to 20,492,704 bytes (891,424 more) for eight more
    pictures; decoding the stored picture at start takes 20.6 to 25.7 ms
    for a photograph and 6.1 ms for a drawn scene. Nine pictures are
    compiled in; `bookshelf.jpg` and `lounge.jpg` stay in the repository
    and are held out until the maintainer has decided on the legible
    text each shows.
13. **A pick of another picture (#686, 2026-12-12; the coordinator's
    decisions; wording to be reviewed by the maintainer).** `RenderSettings`
    gains `picture: Option<NonZeroU8>`: which bundled picture is asked
    for, as a number the application assigns; `None` is the picture the
    cover was built with. The cover does not read it (a test pins that
    settings differing only there draw byte for byte the same): it is in
    the settings so that asking for another picture is a change of
    settings, which the loop answers by building a new cover. Not taken:
    restarting the loop at a pick (a neutral frame at every pick, in a
    meeting), and a second way to swap a cover's picture in place.
    Precedents the UI lane read: OBS's image source and
    obs-backgroundremoval decode on the graphics thread and send a late
    frame; LiveKit decodes elsewhere and keeps the old picture until the
    new one is ready; Jitsi shows an empty background meanwhile. Garim
    follows LiveKit's form: the decode (21 to 26 ms) and the fit (4 to
    6 ms) run on one worker thread, the old picture stands, and the loop
    pays a rebuild measured at 0.5 to 0.7 ms.
    KEPT FRAMES, a new decided effect (section 8's sentence on a change
    of 배경 does not cover it): choosing another background picture while
    a picture is in use (배경 is 이미지; until 2026-12-14 also when the
    face-lost cover's fill was 이미지, which no longer exists) rebuilds the cover like any change of settings, and so drops
    every kept frame: under "the last covered frame held still" the
    output falls from the frozen frame to the solid cover until a face is
    found again, and under the health-mask style a face whose picture
    stood is blurred instead. [2026-12-21: or, after the hold's first
    mask, shown as the frame is. (Entered by the coordinator; wording to
    be reviewed by the maintainer.)] Choosing a picture while none is in use
    changes nothing that is sent. It falls only toward the stricter
    output; keeping the frame would show the old picture behind a frozen
    person after the user chose a new one.
    Stated limits: a loop that is starting while a pick is being
    installed can draw the solid colour, with the status saying "image",
    for at most about one frame after it starts; a running loop never
    does. A pick that fails in any way puts the choice back to the
    picture in use with one warning.

### Amendment, 2026-12-16: a preparation that fails after its loop has stopped

Entered by the coordinator as this ADR's owner; self-approved under the
maintainer's delegation of 2026-12-02 where it is the coordinator's own,
and on the maintainer's word where one is quoted; wording to be reviewed
by the maintainer.

"A preparation that fails falls back to the landscape model for the
process" holds for a preparation whose loop is still running: only a
running loop's inference thread stores the fall-back. A preparation
that fails after its loop has stopped (a leftover thread) is dropped
with its loop's state, and a later loop of the same source asks once
more. This is deliberate: a leftover thread touches only its own loop's
state and never writes what the whole process reads. It costs at most
one more bounded preparation per later loop. Pinned by a test of
`garim-app`'s pipeline (#791).

## Pros and Cons of the Options

### 1. No background effect

- Good, because nothing is built.
- Bad, because the feature the maintainer asked for, for 0.1.0, is not
  there.

### 2. Landscape file on the inference thread

- Good, because no new thread.
- Bad, because every frame costs +3.3 to +3.7 ms of the face cover's
  median on a thread with about 2 to 4 ms left; every 3rd frame buys
  back 1.1 to 3.2 ms of the median while its p95 stays +3.1 to +3.5 ms
  over control on all four clips and a third of live frames use a matte
  two frames old; a hung background run would hang face detection with
  it.

### 3. Landscape file on a thread of its own (chosen)

- Good, because the face cover's timing is unchanged within about a
  millisecond quiet, and a matte of age 0 on every live frame quiet and
  97.6 % under load.
- Bad, because a fourth thread, a hand-over, a matte that can be absent
  for a frame under load, and a left thread when a run hangs.

### 4. General file

- Good, because no lineage question was raised about it.
- Bad, because nearly twice the time (5.33 ms against 2.83 for Garim's
  conversions, one thread); about 0.3 to 0.9 points more IOU on the
  card's table did not buy that.

### 5. RVM

- Good, because the steadiest and least uncertain matte measured.
- Bad, because 84 ms at four threads to 170 ms at one at 720p on the
  M1's CPU, two and a half frame periods at best; its case rests on a
  GPU path not measured.

## More Information

Relates to ADR-0004 (the cover policy), ADR-0007 (the runtime), ADR-0019
(where the host finds its models), ADR-0024 (the conversion route and the
landmark stage's fault rule), ADR-0025 (the standing picture). The
research that planned the feature: `reports/가림 캠 필터 공개코드 조사.md`
and the roadmap's 4A.

Sources read, at these commits (the files and lines are given with each
claim above):

| Project | Commit | Licence |
| --- | --- | --- |
| floe/backscrub | c003ad7 | Apache-2.0 |
| jitsi/jitsi-meet | c98d569 (and 09441c26, the model swap) | Apache-2.0 |
| CapSoftware/Cap, `crates/camera-effects` | 564e4d6 | MIT (those crates) |
| kaito-tokyo/live-backgroundremoval-lite | a748da9 | GPL-3.0-or-later |
| royshil/obs-backgroundremoval | 713d236 (and 0c91b5d, its notices) | GPL-3.0-or-later |
| obs-backgroundremoval/obs-backgroundremoval (2023 mirror) | 75e90ec | GPL-3.0 |
| royshil/obs-detect | a4f4928 | (not recorded) |
| obsproject/obs-studio | 069b13f | GPL-2.0-or-later |
| livekit/track-processors-js | a67a4db | Apache-2.0 |
| funinkina/openeffects | f89f0f6 | GPL-3.0 |
| microsoft/PowerToys (ZoomIt) | d602cb2 | MIT |
| google-ai-edge/mediapipe | aaf5bf0; 4dc4b19 (the docs on Meet) | Apache-2.0 |
| fangfufu/Linux-Fake-Background-Webcam | 73eb71d | GPL-3.0 |
| Volcomix/virtual-background | 99dfe4a | Apache-2.0 |
| google/crosvm | e5a8742 | (not recorded) |
| chromium/chromium (GitHub mirror) | 2bf50cf | (not recorded) |
| microsoft/onnxruntime | e332cb3 | MIT |
| tokio 1.54.1, `ort` 2.0.0-rc.15 | local registry | MIT; MIT OR Apache-2.0 |

Not found: a camera background effect in Chromium's open tree at
3bbda68 or in Firefox's `dom/media` (searchfox queries `backgroundBlur`,
`background blur`, `BackgroundSegment`: 0 files); a project that combines
background replacement and a face blur and documents the order; a Rust
video or audio application with a bounded join and then a detach.

The measurements: the conversion and its equivalence (2026-12-10); the
candidates on the M1 (2026-12-10); the schedules in the pipeline
(2026-12-10, 383 runs). Their notes are kept outside the repository; the
conversion's note enters `research_notes/` with the model's slice, as
ADR-0024's did.

## Amendment, 2026-12-13: with covering off (비활성)

ADR-0004's amendment of 2026-12-13 adds the policy output `NotCovering`. For this ADR it is one more row of section 6's table, and it reads as the rows "show as is" and `NoPerson` do: under 흐림 with a matte the person bare over the blurred camera, with no matte the whole frame blurred; under 이미지 with a matte the person bare over the picture, with no matte the picture alone. So with no matte inside the bound, section 4 holds under 비활성 as everywhere: no camera pixel of the background is shown unblurred because the matte is missing. With the effect off the frame is the camera picture. Section 8's sentence on which frames show the camera picture gains this case. A `NotCovering` frame is never kept for "the last covered frame held still" or for a standing picture, with or without a matte. (Wording to be reviewed by the maintainer.)

## Amendment, 2026-12-14: a second background model, MediaPipe's multiclass selfie segmenter

**What is decided, and by whom.** The background effect gets a second bundled model, MediaPipe's multiclass selfie segmenter (`selfie_multiclass_256x256`), run through the CoreML execution provider on macOS; where that provider cannot run it, the Selfie Segmenter's landscape file of this ADR runs on the CPU exactly as before. The maintainer decided the model on 2026-12-14 ("다중측정모델로 가자"), the providers the same day ("맥은 cereal, 윈은 directml": CoreML on macOS; DirectML on Windows as the direction), approved the rule sentences this needs with leave to adapt their wording ("내용은 거기 맞게 네가 적절히 고치는걸 허용"), and confirmed the coordinator's reading of all of it, the route below included ("응 좋아 이렇게 하면 됨"). This amendment names the model so that it may be added under `licensing.md`; the amendments that follow with the code (how it is run, what happens on a failure, what CoreML writes to disk) are entered with the changes that make them true.

**Why.** The maintainer found the effect's outline far below what they want. Robust Video Matting, which `licensing.md` planned for phase 4 and `CLAUDE.md` named as planned (this ADR listed it as a considered option and decided nothing about it), was stopped before any change: its released weights were trained on a dataset whose agreement limits models trained on it to non-commercial use, which invariant 5 does not allow. A guided filter on the landscape model's matte (draft #728) was a modest step and raised flicker while the person moves. After comparison videos the maintainer chose the multiclass model. The first video they judged by was WRONG: the measurement read the model's logits as probabilities. Corrected videos were sent before the decision was confirmed.

**The model.** `selfie_multiclass_256x256.tflite`, 16,371,837 bytes, SHA-256 `c6748b1253a99067ef71f7e26ca71096cd449baefa8f101900ea23016507e0e0`, from `storage.googleapis.com/mediapipe-models/image_segmenter/selfie_multiclass_256x256/float32/1/`; float32 only. Google's model card: "LICENSED UNDER Apache License, Version 2.0"; it names no training dataset, states no restriction on use, and has no sentence about consent (weaker than the landscape file's card; recorded in its `MODEL_CARD.md`). Bundled as Garim's own conversion to ONNX with explicit padding (16,504,515 bytes, SHA-256 `ba51082d36689b9e2a27ee4685161f03d03c664ca608f0ce33669a8bab3b53fa`), a modified file under Apache-2.0 section 4(b), the conversion recorded in the model card as the landscape file's is. Input: one RGB picture of 256 x 256 in [-1, 1]. Output: six values a pixel for background, hair, body-skin, face-skin, clothes, others. Google's card calls the output probabilities in [0, 1]; the file was measured to give unnormalised values (logits; between −2.41 and 4.22 on the test frames, the six not summing to 1; the TFLite file gives the same), and its metadata names softmax as the step to apply, which MediaPipe's own code applies.

**Where, never who.** Garim takes ONE number a pixel from the model: `1 − softmax(logits)[background]`, how likely the pixel is a person. The six logits are read to compute that number and for nothing else: no class map, no per-class value, no region of hair, skin or face is returned, logged, written or shown, and the type that runs the model has no output but that one weight. The logits themselves are held only in the run's own output buffer, as every buffer of a run is, until the next run overwrites them or the segmenter is dropped; nothing reads that buffer but the reduction to the one weight. The model finds where a person is; it does not tell people apart (invariant 2).

**The route (the maintainer's, by the confirmation above).** Considered: A, the new model only where the provider runs it and no effect elsewhere; B, the new model where the provider runs it and the landscape model elsewhere; C, one model everywhere with a larger age bound for a matte (section 3). B was taken: on a CPU the new model costs 43 ms a run on four threads and 131 ms on one (Apple M1, the product's ONNX Runtime 1.31.0), so that under section 3's bound of one frame, which stays, about half the frames or all of them would have no matte; through CoreML it costs 18.7 ms and no frame was without one at 30 frames a second. No precedent was found for choosing between two models by the provider that runs (obs-backgroundremoval ships several models; linux-broadcast names one in its configuration; neither chooses by provider); B stands on that measurement.

**What it costs and what it does not mend** (measured 2026-12-14; a recording and six two-second moments; no ground truth; Python with another runtime build for the quality figures, so they describe the model more than the product's chain): against the landscape model through the same post-processing, flicker lower on all six moments and about equal on a hard arm wave; the person's area 1.04 there, 0.73 on a dim moment and 0.94 on a frame-edge moment; more detached pieces (1.63 against 0.26 a frame) and more far specks on the recording; strongly motion-blurred limbs are still lost (the model's own card lists fast motion as a limit). The installation grows by about 16 MB. Each opening of the effect's stage prepares the CoreML session (measured 0.6 to 4 s; figures from repeated starts are entered with the code), and frames in that time have no matte (section 4).

**Windows and Linux.** The landscape model runs there as before. DirectML is the maintainer's direction for Windows; open, for the Windows phase: the DirectML build of ONNX Runtime stopped at 1.24.4 while Garim pins 1.31.0; its repository says it is in maintenance mode; `DirectML.dll` carries Microsoft's own licence, and whether it may be bundled or the system's copy used is a licence question under invariant 5. Linux has no vendor-neutral route that was verified. The model file is carried by every packaging that carries the manifest's models (ADR-0019), and is used only where a provider is wired.

**New public surface of `garim-vision`** (documented where it is declared): `SegmenterKind`, `segmenter_input_for`, `MulticlassSegmenter` with `new`, `prepare` and `run`, `Provider`, the two `SEGMENT_MAX_*` constants; in `garim-render`, `MATTE_SIZES`.

**Robust Video Matting** leaves the plan and joins the models that are never bundled (`licensing.md`, `CLAUDE.md` invariant 5). ADR-0001's two sentences on it ("Ability to bundle GPL-3.0 weights (RVM) as the high-quality matting path."; "Good, because RVM (GPL-3.0 code and weights) can be bundled and selected automatically when a GPU execution provider is present.") no longer hold for RVM's released weights; ADR-0001 gets a note under each that says so and points here. Its decision, the licence, is untouched.

Accepted (maintainer, 2026-12-14; "응 좋아 이렇게 하면 됨").

## Amendment, 2026-12-15: the effect starts on the landscape model and switches

The amendment of 2026-12-14 says that each opening of the effect's stage prepares the CoreML session and that frames in that time have no matte. Measured on the notarised test build (the macOS lane's notes of 2026-12-14), that time is 0.3 to 0.8 s at an ordinary opening, 1.3 to 1.5 s when Garim's cache entry is absent, and 5.6 to 7.2 s when the system's own shader cache is absent too (a first start; after a system update), in which the user is not shown: the whole frame is blurred, or the picture stands alone. The maintainer decided on 2026-12-14 ("다"): the effect starts on the landscape model at once and switches to the multiclass model when it is ready.

**What changes.** At every opening of the stage (the effect switched on, a loop's start, after a failed multiclass run) the landscape model is built and runs as it does where no multiclass model is installed, so the first matte comes as before. A thread of its own per loop prepares the multiclass session (the same hash check, cache entry, sweep, build and one retry as before); nothing in the frame path waits for it. When the session is ready the stage switches between two runs: the matte thread takes the prepared segmenter and runs that frame's input with it, the state that smooths one matte into the next is reset, and the landscape session is dropped. The matte thread itself can no longer build the multiclass model. The prepared session is dropped when the effect is switched off and when the loop stops: nothing of it is held while the effect is off or Garim sleeps, and each opening prepares again (warm, from the cache on disk). One preparation runs at a time for a source.

**Failures.** A preparation that fails falls back to the landscape model for the process, as a failed multiclass build did, with one warning line. A preparation that never returns leaves one thread waiting and the process on the landscape model; no other is started. A multiclass run that fails counts toward the multiclass model alone (three counted failures, or one fatal one, fall back, as before); after a counted failure the landscape model is built again and a new preparation is asked for, and a restart-class failure holds back only that next request. The landscape model's own failures are handled as before; it is now the first to run, so a machine on which it cannot run has no effect even where the multiclass model could have.

**What it costs.** A switch itself costs no frame: the frame at the switch has the multiclass model's own matte. A counted multiclass failure costs a few frames without a matte (the landscape model is built again), one more than a landscape failure costs. Measured on the second notarised test build (the macOS lane's note of 2026-12-15, an Apple M1; a replay tool that runs the product's pipeline over recorded clips, and the installed bundle): the first matte comes at the second frame sent in every run, where it came at the twelfth to the eighteenth before (the twenty-ninth with Garim's cache entry absent); twenty runs over four clips all ended on the multiclass model with one preparation each and none fell back; the switch follows the preparation's end by 2 to 40 ms, which is 0.4 to 0.7 s after the effect opens at an ordinary opening, 1.3 to 1.4 s with Garim's cache entry absent and 6.3 to 6.5 s when the system's shader cache is absent too, the background drawn behind the person from 0.15 s on in each case; the landscape model's run beside a preparation has a median of 3.4 to 4.1 ms against 3.3 to 4.2 ms alone (few samples: a preparation is short); the process holds 105 to 110 MB more from the switch on, and no higher peak was seen at the switch (one sample a second). A process ended in the middle of a first preparation ends at once, and the next start runs the landscape model and switches without an error. Not yet measured, needing a person at the window: the time a session's drop takes, the memory after the effect is switched off or the loop stops, and the frames under a real call application. Whether the picture visibly changes at the switch (the two models draw the person's edge differently) is looked at on that build by the maintainer; a cross-fade is not built.

**Considered.** A longer preparation bound (ten or fifteen seconds): the user would still be unseen for six seconds at a first start and for up to a second at every opening. Preparing once per process and keeping the session: the session is dropped at every off edge, loop stop and failure, so "once" would have meant the landscape model for the rest of the process after the first of them, or about 110 MB held while Garim sleeps. [2026-12-27, #996: two stated limits. A stage closed by rule while the effect is on keeps a prepared model until the next switch-off or the loop's end. A fall-back stored by another loop of the same source, after this loop's drop has read the choice, leaves the kept model loaded until this loop's next off or its end. Each is about 110 MB of memory and no camera picture: a kept session has never run. With the effect off the slot is emptied as before, so under 그대로 no model stays loaded once the matte thread has taken the switch-off.] Warming only the cache in the background and building from it on the matte thread: 0.3 to 0.8 s without a matte at every switch. Precedents read for the shape: Unity's and Unreal's use of a placeholder while a shader or pipeline state compiles on another thread, and Apple's guidance to load a model asynchronously and to unload one that is not in use (WWDC23, session 10049); against it, Jitsi Meet passes the unprocessed frame while its effect is not ready, which the cover policy rules out here; no video filter was found that starts on a small model and swaps. At the switch, Jitsi re-seeds its mask smoothing when the mask's size changes and MediaPipe's smoothing calculator refuses a size mismatch; none cross-fades.

**Left for a following change.** The stage's "preparing" state and its five-second bound can no longer be entered (the matte thread builds only the landscape model); they are removed after the maintainer has seen the switch on the test build, so that one revert returns to the earlier order until then.


## Amendment, 2026-12-17: the temporal weight is removed

Entered by the coordinator; the choice is the maintainer's; wording to
be reviewed by them.

**The request and the choice.** The maintainer (2026-12-17): "배경기능
말인데, 지금은 사람이 움직일 때, 움직인 위치기준으로 은은하게 바뀌잖아. 이
효과때문에 배경이 보이게 되는 문제가 있어. 구글밋은 이 효과가 없어서 오히려
배경이 깔끔하게 떨어져 보이는 느낌이 있거든." Shown a 2×2 sample video
(the product's own model on the development Mac, the bundled living-room
background, a Commons clip under CC BY 3.0) and the table below, and
asked (가) no blend or (나) mixing only where the model is unsure at a
ratio of 0.5, they answered: "누적을 없앰".

**What changes.** Each matte is made from the run on the one frame it
was run on; no other frame's run or matte weighs in it. Item 7's
temporal weight ("one temporal weight"; `s = (1 - w) * p + w * s_prev`
with `w = 0.75^(dt / T)`; its resets) is removed with what existed only
for it: the smoothing state, the stamp of the previous input, and the
rule that an input with `dt = 0` makes no matte (two inputs of one
generation with equal capture time now each make their matte; such
times come from a replayed clip's own stamps, not from the system's
clock). Item 7's sentence that a change of the weight is a look
decision now speaks of the smoothstep's bounds alone. Item 8's rule
sentence ("the matte is smoothed over time, so an outline up to about a
quarter of a second old still weighs in it") is replaced in
`privacy-invariants.md` in the same change, and the kept state listed
there loses the smoothing state. The stated limit about the room behind
a moving edge (the trail's timings under the weight) no longer applies:
a matte holds nothing of an earlier frame. Where this ADR names the
smoothing state among what a switch-off, a new capture generation, a
failure or the switch between the two models clears, there is none to
clear: the probabilities and the working mattes are zeroed as before.
The tests `the_smoothing_weight_decays_with_the_gap` and
`a_starved_matte_thread_does_not_show_an_old_outline` are removed with
their subject; `a_matte_is_made_from_its_own_frames_probabilities_whatever_came_before`
proves the stronger statement for any gap. The matte store's age bound
is unchanged: a frame may still be composed under a matte run at most
`MATTE_AGE_BOUND` frames earlier.

**Precedents** (sources read on 2026-12-17; they disagree). No temporal
filter on the mask: Volcomix's virtual-background
(`github.com/Volcomix/virtual-background`, 99dfe4a91257: no earlier
mask enters its pipeline), obs-backgroundremoval's main
(`github.com/occ-ai/obs-backgroundremoval`, 8645b974984d: the temporal
factor of its release 1.5.0 is gone), MediaPipe's selfie segmentation
graphs and its Tasks image segmenter. Not known: Google Meet. Its code
was not read; what Google published
(`research.google/blog/background-features-in-google-meet-powered-by-web-ml/`
of 2020, `research.google/blog/high-definition-segmentation-in-google-meet/`
of 2022, and the HD model card) describes a joint bilateral filter and
light wrapping and no temporal step, which does not show that there is
none. A small weight on the previous
mask: obs-backgroundremoval 1.5.0 (`src/background-filter.cpp:282`, the
default 0.85 for the new mask, applied at l.604-614) and backscrub
(`github.com/floe/backscrub`, c003ad7128c3,
`lib/libbackscrub.cc:330,339,355`: `(val & 0xE0) | (out[n] >> 3)`, an
eighth of the previous value, by a bit shift, under a mask already
thresholded to 0 or 255). Mixing only where the model is unsure:
MediaPipe's `mediapipe/calculators/image/segmentation_smoothing_calculator.cc`
(`github.com/google-ai-edge/mediapipe`, the file's last commit 4a2f1fbd
of 2026-11-03, l.218-242): `new + (prev - new) * uncertainty * ratio`,
where the uncertainty its code computes is the squared binary entropy of
the new value (by a polynomial; the file's comment states another
formula). A heavy weight on the previous mask: Jitsi
(`github.com/jitsi/jitsi-meet`, 97b37d0979c3,
`react/features/stream-effects/virtual-background/BackgroundFrameProcessor.ts:15`,
`DEFAULT_TEMPORAL_BLEND_RATIO = 0.75`), which this ADR had followed.
Garim now does what the first group does (Volcomix,
obs-backgroundremoval's main, MediaPipe's selfie graphs); nothing of any of them is
copied. The precedents this ADR cites for the smoothing at the switch
between the two models (Jitsi re-seeding its mask smoothing; MediaPipe's
calculator refusing a size mismatch) are history with it.

**The measurement** (2026-12-17; ten ordinary clips, both models, the
development Mac quiet: each run's load 2.8 to 8.1, every run stepping at
least 90 % of its frames; a measuring branch that is not merged; per
matte step, landscape / multiclass, 720p pixels where a count):

| | the weight of item 7 | no blend | squared entropy, ratio 0.5 | ratio 0.7 | ratio 0.9 |
|---|---|---|---|---|---|
| replacement background over the person, moving steps | 251 / 181 | 0 / 0 | 16 / 2.6 | 85 / 49 | 328 / 251 |
| the person's old place still covered, moving steps, above "no blend" (the mean over the ten clips of the paired difference) | +661 / +1133 | 0 / 0 | −112 / +50 | −239 / +6 | −566 / −121 |
| crossings of alpha 0.5 on still steps | 14.69 / 24.01 | 7.66 / 13.10 | | | |
| crossings on all steps | 16.9 / 29.3 | 10.7 / 17.6 | 12.5 / 19.9 | 12.6 / 21.2 | 11.0 / 20.5 |
| one-step holes (person on both sides, background between) | 11.7 / 2.7 | 2.3 / 1.2 | 0.91 / 0.27 | 3.1 / 0.41 | 53.8 / 25.0 |

Paired by clip against the weight of item 7, "no blend" is lower on 7 to
10 of 10 clips on these measures. Against mixing at 0.5 it has more
one-step holes (by 1.4 / 0.94 px a step of 921,600: likely below what is
seen) and fewer crossings. The measures' limits: the first row is 0 by
construction for a rule that follows the model; no measure is ground
truth; a hole measure that takes the earlier chain as the person, on
which "no blend" reads worse on 7 to 9 of 10 clips, is left out of the
table because it favours that chain by its construction.

**Not fixed, and said to the maintainer.** With `smoothstep(0.10, 0.50)`
alpha reaches 0.5 at a probability of 0.30, so about 4000 px a step on
the landscape model and 2800 on the multiclass one, which the model
calls background, are drawn as the person, in every rule and at rest: of "the room at the place the person left" the temporal weight
made about a tenth on the landscape model and a fifth on the multiclass
one; the rest is this halo. It is the next question, measured on its own
(halo against holes).

**The guided filter of pull request #728** reads the smoothing state and
carries its own change of the kept-state sentence; it needs a redesign
onto the probabilities before it can be taken up.

## Amendment, 2026-12-18: the probabilities are blurred before the smoothstep

Entered by the coordinator; the decision is the maintainer's, against
the coordinator's recommendation; wording to be reviewed by them.

**What was seen.** With the temporal weight removed (the amendment of
2026-12-17), the maintainer said of the landscape model's half of the
before/after clips: "계단이 살짝 거슬리긴 하네". The cause, measured on
one step of each model (seven stills each, 2026-12-17): the landscape
model's output is nearly binary (1.42 % of matte values strictly between
the ends; 2.99 % on the multiclass model), and a 256 × 144 field of that
kind scaled five times bilinearly shows steps whatever the order of
smoothstep and scale: stepping after the scale left them as they were.
The temporal weight had smeared them over frames.

**What changes (item 7).** The smoothstep's input is the run's
probabilities after a 3 × 3 binomial blur (1 2 1 / 2 4 2 / 1 2 1,
sixteenths) at the matte's own size, done in place, the plane's edge
values repeating past its edges, for both models. Before the blur every
value is cleaned: NaN becomes 0 and the rest are clamped to [0, 1],
which is what the smoothstep made of such values already; whether the
models' outputs always lie in [0, 1] was not verified, and the cleaning
is what makes the blur safe either way. Nothing more is kept: the kept
probabilities are the blurred ones of the last run, zeroed where they
were zeroed before, and each matte is still made from the run on its
own frame alone. On the multiclass matte, 256 × 256 stretched to a 16:9
frame, one texel is about 5 px across and 2.8 px down, so the blur is
not the same width in both directions there.

**The measurement** (2026-12-18; ten ordinary clips, the 30 s of most
motion of each, both models; 8,674 landscape and 8,554 multiclass matte
steps; no temporal weight in any column; a measuring branch that is not
merged; per step, frame pixels at 1280 × 720 where a count; J is
Jitsi's kernel and order, measured for comparison only):

| | today (landscape) | blurred | J | today (multiclass) | blurred | J |
|---|---|---|---|---|---|---|
| ramp width, 0.1 to 0.9 alpha, median / 90th percentile (px) | 5.6 / 11.5 | 6.9 / 8.7 | 23.2 / 27.4 | 4.4 / 7.6 | 6.1 / 7.9 | 25.8 / 29.2 |
| halo: alpha ≥ 0.5 where the model's value is under 0.10 | 92.5 | 708 | 10,366 | 4.7 | 170 | 18,699 |
| the same at alpha ≥ 0.1 | 2,449 | 4,333 | 32,370 | 829 | 2,238 | 37,436 |
| cut: alpha < 0.5 where the model's value is over 0.90 | 29.6 | 0.1 | 0.0 | 0.0 | 0 | 0.0 |
| mean alpha where the model's value is in [0.10, 0.35] | 0.31 | 0.46 | 0.72 | 0.19 | 0.35 | 0.68 |
| crossings of alpha 0.5, still steps / moving steps | 7.9 / 14.0 | 10.4 / 22.8 | 12.7 / 53.7 | 12.5 / 24.6 | 18.7 / 42.3 | 25.8 / 147.7 |

On the landscape model the halo of the blurred matte is 6.5 to 9.4
times today's in every one of the ten clips, a little larger on still
steps than on moving ones. A measure of the contour's bending was
dropped before any clip was read: on a synthetic disc it could not tell
a stepped outline from a smooth one. By the kernel's arithmetic with the
bounds (0.10, 0.50): a straight edge gains one texel of alpha 81 outward
and loses nothing inward; a one-texel gap of background between two
person regions closes (alpha 255); a two-texel gap is tinted (81, 81);
an isolated person texel becomes 81 with a ring of 3. In the clips such
gaps were rare (69 gap texels in the landscape steps, none on the
multiclass model, at collars and shoulders; no gap between fingers
occurs in this set).

**The decision.** The coordinator recommended not building it (it
trades the steps, seen on macOS for the 0.4 to 0.7 s before the
multiclass model takes over and where that model cannot be used, for
more halo and more flicker at rest on both models, and the multiclass
model has no steps to remove). Shown the table and four before/after
clips, the maintainer decided: "아냐 흐리게 한 뒤 자르게 하는걸로
그대로 가자 모두" (2026-12-18): the blur, for both models.

**Precedents (read at source on 2026-12-17; none does this).** Jitsi
(`github.com/jitsi/jitsi-meet`, 97b37d0979c3,
`react/features/stream-effects/virtual-background/compositor/WebGLCompositor.ts:33-44, 63-71`
and `BackgroundFrameProcessor.ts:45-55, 254`) uses the same 1-2-1
kernel with taps SIX matte texels apart, in effect in the order blur,
scale, step, with a snap back to the raw mask where the camera
picture's edge is strong. Volcomix's virtual-background and
obs-backgroundremoval's main filter at frame size. The place of this
blur (before a smoothstep at matte size) and its reach of one texel are
Garim's choice from pictures and from the table above: no precedent was
found for either among the five projects of the amendment of
2026-12-17. The idea of a small blur to hide the upscale's artefacts is
Jitsi's stated reason for its own.

**Not fixed, and larger now.** The halo of the smoothstep's low bound
(the amendment of 2026-12-17, "Not fixed"): the blur adds to it, by the
figures above. The bounds are a separate question. Jitsi's edge snap, a
wider reach and the frame-size filters were not built.

**Cost.** The blur lives in `garim-app` (the matte thread's step), which
has no row in `crates/garim-core/benches/BUDGETS.md`; `person_weights`,
on the same thread, has one (0.82 ms measured). The blur's cost is
measured on the measuring branch and recorded in the pull request that
carries this amendment.

**The guided filter of pull request #728** would now read blurred
probabilities; its redesign onto the probabilities (the amendment of
2026-12-17) takes that into account.

## Amendment, 2026-12-20: an older matte, less than 200 ms and at most six frames older

Entered by the coordinator; the decision is the maintainer's; wording to
be reviewed by them.

**What was seen, and why.** The maintainer, on the real screen
(2026-12-20): under 이미지 the sent picture alternated several times a
second between the background picture alone and the covered person.
Section 3 used a matte only when it was run on that frame or on the one
before; with none, section 4 sends the picture alone; and the
multiclass model's run takes about one frame interval, so a run that
ends a little late leaves a frame without a matte.

**The figures before this change** (Apple M1, release builds of the
product's code, a camera at 1280 × 720 and 30 fps; the share of effect
frames without a matte):
- 2026-12-14, a signed build of the multiclass model's draft (CPUAndGPU),
  Garim's window closed and one reader unless said: no added load 0.5 %,
  0.06 %, 0.2 %; CPU load 0.3 %; GPU load 33.3 %, 9.6 %, 16.6 %; a
  reader encoding H.264 with a second reader 5.2 %; Garim's own window
  open and no reader 34.7 % (one 39 s run, not a clean one).
- 2026-12-20, live, Garim's window open and no reader: 31.5 % and
  45.1 % under the mask style, 49.5 % under emoji (so not the mask
  stage).
- 2026-12-20, the product's effect path replayed at 30 fps over four
  clips, the machine idle, two runs each: the landscape model one frame
  per run (the first); the multiclass model 0.9 % to 25.3 %, its run
  25.0 to 33.4 ms at the median and 56.9 to 107.1 ms at most, the runs
  with a median near 33 ms being those with 12 % to 25 %.

The amendment of 2026-12-14's "through CoreML it costs 18.7 ms and no
frame was without one at 30 frames a second" is a standalone probe's
row for CoreML's compute units ALL; the product asks for CPUAndGPU,
which the same probe gave as 20.2 ms and 4.1 % without a matte, and
later probe runs as 0 to 0.4 %. The share moves with the condition. The
hypothesis that fits both days, not measured (nothing logged a live
run's time): work that shares the GPU with the model, Garim's own window
drawing the preview or another GPU load such as a meeting app's, slows
the run past the frame interval. It is likely not a regression since the
model went in: the live figures of 2026-12-20 are the size of the
2026-12-14 window-open row, the only like-for-like figure (one unclean
run, on a draft before #824 and #834).

**The decision.** Asked "사람 영역의 나이 한도를 '한 프레임'에서 '약
0.2초'로 늘려도 됩니까?", with section 3's sentence, its reason, the
precedents, the cost and the other routes, the maintainer answered:
"응 해보자" (2026-12-20).

**The rule** (`garim-core`, `Matte::usable_for`). A matte is usable for
a frame when it is stamped, of the same capture generation, not run on
a later frame, and either
- run on that frame or on the one before it (`MATTE_FRAME_BEFORE`, 1),
  whatever their capture times; or
- captured less than 200 ms before the frame (`MATTE_AGE_TIME`,
  strictly less) and at most six frames earlier in the capture sequence
  (`MATTE_AGE_CAP_FRAMES`, 6).

When the frame's capture time is earlier than the matte's (time gone
back), only the first clause applies. Past the rule the frame has no
matte and section 4 applies as before. The first clause is section 3's
rule, kept: time alone would refuse the frame before on a feed slower
than 5 fps, where the person shows today. The second is bounded by time
because a count of frames alone stretches at low frame rates (six
frames are 0.4 s at 15 fps). Its cap of six frames, 200 ms at Garim's
target of 30 fps, is there because capture times are arrival times:
frames that arrive in a burst after a stall, or stamps that repeat,
could make an old matte look young. In a steady state the oldest matte
used is about the wait for the matte thread to take the newest input
plus two consecutive runs, less the output's own latency, so 200 ms
covers steady runs up to about 90 ms, not more.

**The earlier decisions it touches.** The amendment of 2026-12-14 took
route B "under section 3's bound of one frame, which stays", and did not
take C, a larger age bound; route B stands, and the bound is changed on
the maintainer's word above. The amendment of 2026-12-17 answered their
request about the room showing where the person moved; an older matte
brings back a cost of that kind. Inside the old outline where the person
no longer is, the current camera pixels show: the room where the person
was, at full opacity, for as long as the rule allows. A part of the
person that moved outside the old outline is hidden by the picture;
under the mask style that can be the eyes and forehead, with the mask
drawn over the picture. No face is uncovered by it: the face covers are
drawn after the composite from the frame's own plan, and no policy
reads the matte.

**Considered, with precedent.** Fifteen projects and vendors were read:
the seven of section 3, and on 2026-12-20 obs-backgroundremoval 1.1.13
and its main, LiveKit's track processors, Linux-Fake-Background-Webcam,
BigBlueButton, Apple Vision's and NVIDIA Maxine's documentation, and
Google Meet's post of 2020. One states an age bound, in time: Cap,
750 ms on its Linux camera path. The others reuse a mask with no bound
(every 2nd, 3rd or 6th frame, or a user's choice of 1 to 300), never
pair a frame with an older mask (MediaPipe drops frames; LiveKit and
BigBlueButton segment every frame synchronously and lose frame rate),
or end reuse on a change (obs-backgroundremoval's main: a motion gate,
and any skipped frame ends it). None states an age bound as a frame
count. Not opened: Chromium's video-effects service, ChromeOS, Firefox,
Windows Studio Effects, Teams. Garim follows Cap in bounding by time,
far tighter, because section 3's reason stands, and keeps the
frame-before clause. Not taken now: falling back to the landscape model
when the multiclass one cannot keep up (Google Meet switches to lighter
models on low-end devices by a rule it has not published; no other
project read does it automatically), the next route if the figures
after this change call for one; CoreML's compute units ALL (the probe's
fastest row; CPUAndGPU was chosen for cold starts and pacing under
load); lowering the preview's own GPU cost, which the hypothesis points
to for the window-open condition and which would not help under a
meeting app's load; waiting for a matte; a blur in place of the picture
alone (section 4 is the maintainer's and is not reopened).

**What is recorded.** The "loop stopped" line gains, after
`matte_frames_1`: `matte_gaps`, the runs of effect frames without a
matte that follow one with a matte, each run counted once; `matte_ages`,
the effect frames with a matte by how many frames older the matte is (0
to 6), with one cell for a matte of the frame before that only the first
clause allows; `matte_runs_0` and `matte_runs_1`, the matte thread's
runs by model and by time (under 20, 33, 50, 66 and 90 ms, and 90 ms or
more). They are counts only. The replay tool's summary prints the same.

**Stated limits.**
- At 60 fps the second clause reaches 100 ms (six frames), less than
  the time allows.
- At 30 fps the sixth older frame sits on the 200 ms boundary and is in
  or out with the camera's exact rate.
- After a failed run or a closed stage the last good matte serves until
  the rule refuses it (at most six frames and 200 ms).
- A frame kept for the standing picture or the freeze may carry an
  older outline.
- The window's note that no matte applies (section 4) can come up to
  about 200 ms later.

**Measured after the change.**

On the live camera on 2026-12-20, a release host of the branch
(c91e2ee9), the mask style, 배경 = 이미지, the maintainer in front of it;
two loops of one run, read from the "loop stopped" lines:

- Garim's window open, no reader, about two minutes: 3650 effect
  frames, none without a matte (31.5 %, 45.1 % and 49.5 % before);
  `matte_gaps` 0 (about 3.8 runs of matte-less frames a second before).
  The matte used was of the same frame 15 times, one frame older 2830,
  two 780, three 23, four 2, five or six 0: under the earlier rule the
  805 frames of the last four cells (22 %) would have had none.
  Multiclass runs: 1022 under 33 ms, 2293 under 50 ms, 88 under 66 ms,
  5 under 90 ms, none longer: with the window open two runs in three
  take longer than a frame interval, the first measurement of the run's
  time in the live product.
- A second loop of 46 seconds in the same run (which of the planned
  conditions it was is not recorded): 1340 effect frames, one without a
  matte (the first), `matte_gaps` 0; the matte one frame older 928
  times, two 326, three 39, four 2; multiclass runs 412 under 33 ms,
  704 under 50 ms, 81 under 66 ms, 10 under 90 ms, none longer.

Two more runs of the same bundle that evening, to tell whether Garim's
own preview is what slows the run:

- Garim's window on the main screen, no reader, 55 seconds: 1572 effect
  frames, `matte_gaps` 0; multiclass runs 45 % under 33 ms, 46 % under
  50 ms, 9 % under 90 ms, none longer.
- A reader app showing Garim Camera, Garim's window on Settings nearly
  throughout (the maintainer's word; the log does not mark the screen),
  130 seconds in one loop: 3703 effect frames, `matte_gaps` 0; runs
  39 % under 33 ms, 51 % under 50 ms, 10 % under 90 ms, three longer.

With the preview not drawn the run was no faster, so the hypothesis
above found no support as far as the preview goes. The two runs differ
in two things (the preview, and a reader drawing the picture itself), so
they show that the preview is not needed for a slow run, not what it
costs alone. Why the window-closed runs of 2026-12-14 did so much
better is not explained.

Not measured: the window closed with a reader, and a meeting app, each
as its own loop; a recording with fast movement. The figures of
2026-12-14 for those conditions stand as the only ones.

The maintainer, watching that run: "좋아 일단 이렇게 가자". The value is
theirs to revisit; nothing was said of the trailing edge under fast
movement.

**Lines of this ADR it changes.**
- Section 3, "one at most `MATTE_AGE_BOUND` frames earlier … The bound's
  value, one frame, is the maintainer's": the bound is the rule above.
- Section 5, "With the bound of item 3 a hung run already leaves every
  frame after the next without a matte": every frame past the rule's
  reach from the last matte.
- Section 5, "its own matte is discarded by the bound": still so; a run
  declared hung returns at least a second late, past the rule.
- Section 8's copy of the invariant sentence, "on one at most
  `MATTE_AGE_BOUND` frames earlier of the same capture generation":
  reads as `privacy-invariants.md` now has it.
- Stated limits, "(0.2 % of live frames in the load step": the landscape
  model's figure in the replay under load of "Numbers"; the multiclass
  model's are above.
- The amendment of 2026-12-14, "which stays": no longer.
- The amendment of 2026-12-17, "`MATTE_AGE_BOUND` frames earlier": the
  rule above.

The constant `MATTE_AGE_BOUND` no longer exists; wherever this ADR names
it, or a matte's age bound, it is read as this rule.

## Amendment, 2026-12-22: the matte is closed and eroded by one texel before the blur, and the bounds are 0.30 to 0.55

(Entered by the coordinator; wording to be reviewed by the maintainer.)

**What the maintainer saw and said.** On the background picker's preview
(2026-12-22): a band round the person; the proposal to weaken the matte's
dark part so that the edge moves inward and to firm it. Shown panels of
the bounds (0.30, 0.55): "띠를 더 안쪽으로 옮길 수 있어? 아직 보이는 것
같아서". Shown seven columns (six pairs of bounds further in, and
(0.30, 0.55) on probabilities eroded by one matte texel before the blur),
with the cost of the last named to them (anything up to two texels wide
is no longer drawn: a headset's boom microphone was mostly cut away in the
panel): "맨 마지막으로 하자", and again "7번째".

**The chain, item 7 restated.** On the matte thread, at the model's
resolution, for both model kinds: the probabilities are cleaned (NaN,
negatives and −0.0 become +0.0; values above 1 become 1); CLOSED (a 3×3
maximum, then a 3×3 minimum); ERODED (a 3×3 minimum); blurred (the 3×3
binomial of the amendment of 2026-12-18); then `smoothstep(0.30, 0.55)`.
Every pass repeats the plane's border: outside the plane is neither
person nor background. The output thread is unchanged. The bounds 0.10 to
0.50 of item 7 and of the amendments above are replaced.

**Why the closing.** The maintainer chose the plain erosion's look. The
plan's first reading found a cost not named to them, though the headset
panel they chose from shows it (a patch of backdrop inside the ear cup): a
3×3 minimum grows a one-texel dip of the probability inside the body into
a hole that the blur no longer heals. Measured: with the plain erosion,
482 interior texels drawn below half in 137 of 7,439 steps (landscape), in
three clips of ten (65 of 896 and 61 of 380 steps in the two worst: about
two a second over those clips); with the closing first: none. The measure
counts dips up to 2×2 texels inside an area the model calls person
firmly; larger ones are not counted. The outline is nearly where the
chosen column had it ("person not drawn" 4,303.1 px a step against the
plain erosion's 4,578.6; the coordinator looked at panels of the same
moments on 2026-12-22 and sent the maintainer two of them with the
reason, in the session's conversation). A third form, eroding the outline
only and keeping the interior (the "core matte" idea), was weighed and not
measured.

**The measurement** (the tool of the 2026-12-18 amendment on branch
`measure/matte-bounds`, d137d01e, never merged; its control reproduces the
12-18 runs step for step: 9,717 of 9,732 steps equal as text, the UI
lane's note `matte-bounds-control-2026-12-22`; ten clips of 30 s, twenty
replays, both model kinds; per step at the frame's size, 1280×720; today |
this chain):

| | landscape | multiclass |
|---|---|---|
| firm halo (alpha ≥ 0.5 where the model < 0.10), px | 724.7 → 11.0 | 166.8 → 0 |
| ring (alpha ≥ 0.1 where the model < 0.10), px | 4,364.8 → 21.7 | 2,210.5 → 0 |
| person not drawn (alpha < 0.5 where the model > 0.90), px | 0.1 → 4,303.1 | 0 → 2,222.2 |
| ramp, median px | 6.90 → 5.65 | 6.16 → 4.32 |
| crossings of alpha 0.5, at rest and moving in sum | 61.2 → 58.6 | 111.3 → 104.4 |
| interior holes (dips up to 2×2 texels) | none → none | none → none |

The "at rest" column of the 12-18 flicker measure is not read for this
chain: it classes a crossing by the texel's own probability change, and
after a minimum or maximum a texel's alpha follows its neighbours'.

**The cost, stated.** The outline lies one matte texel inside the model's
(about 5 px at 720p on the landscape plane; 5 px across and 2.8 px down on
the multiclass one): the "person not drawn" row is that ring, a larger
share of a small or distant person. Narrow attached parts kept, as shares
of what today's chain draws: up to two texels wide 22.5 % (landscape) and
22.9 % (multiclass); up to four 34.9 % and 31.7 %; up to six 44.5 % and
39.0 %. By the window's shape (a square): parts of the person up to two
texels wide along a row or column, and up to about 2.8 texels across a
diagonal, are not drawn unless the closing joins them to something; and
the closing fills gaps up to two texels wide along a row or column (10 px
at 720p; 5.6 px down on the multiclass plane) and up to about 2.8 texels
across a diagonal gap (about 14 px at 720p on the landscape plane). In a
filled gap the camera's picture is drawn as person: under 흐림 the room
behind shows sharp where it should be blurred; under 이미지 the user's real
room shows where the chosen picture should be, which is what the effect is
there to hide; such a gap can be anywhere the outline has one (between an
arm and the body, between fingers). Not looked at: the ten clips hold no
spread fingers and no narrow gap at the arm. Where the clips do have such
gaps the closing draws them: the firm-halo and ring rows of this chain
(11.0 and 21.7 px a step, landscape) are those fills (the plain erosion
has 0.0 for both). The edge is stepped when enlarged three times (the
matte's texel; seen by the coordinator on the eroded columns and recorded
by the UI lane for (0.30, 0.50)).

**What was found on the way.** The half-alpha line depends only on the
bounds' midpoint (the smoothstep is 0.5 there); the ring depends on the
ramp's width too. The halo came with the 12-18 blur at the low midpoint
0.30: the drawn edge sat outside the model's own line. With bounds alone
the knee, on the landscape model, is at a midpoint of 0.40 to 0.425 (98 to
99.5 % of the firm halo gone for 5 to 10 % of the two-texel-wide parts);
(0.30, 0.55) alone left 96.6 px of halo a step. A rim analysis of one
frame (one clip, three rows) finds two things at (0.30, 0.55): the ring
(alpha 0.1 to 0.6 over wall), and inside the edge the camera's own mixed
pixels (the edge spread over 5 to 6 px by lens and encoder), which no
bounds reach until the line sits up to a texel inside.

**Precedent.** Shrinking a matte ("choke", "erode") is an established
operation: Nuke 17.1v3's documentation of its matte tools and of Keylight
(learn.foundry.com; Keylight's page advises against eroding), Blender
4.2.0 (`COM_KeyingNode.cc:281-297`: its core matte, which by inference is
eroded with the rest), FFmpeg n7.1 (`doc/filters.texi`, `erosion`), OpenCV
4.10.0 (`imgproc.hpp:2291-2302`), After Effects' Simple Choker (the
vendor's help page, Wayback snapshot of 2025-11-26); After Effects' Matte
Choker was not read. Before shrinking: obs-backgroundremoval at 3f8bc140
has a contour step (`src/background-filter.cpp:628-652`; the code was
read, its effect inferred) and a feather (`:674-684`, which may itself
pull the edge inward at its default: inferred, not confirmed); Primatte
erodes a separate core matte before combining it with the edge matte. No
tool read closes and erodes GREY values and then softens: Garim's order on
grey values is its own. Both webcam tools read that use morphology grow
the person or default to off. On the bounds: Jitsi's (0.10, 0.50) is from
jitsi-meet c98d569 (item 7); the UI lane's two notes of 2026-12-22 read
different files of Jitsi (one finds an edge snap and a temporal average
round the bounds and (0.28, 0.65) in higher tiers; the other, at b9e274ce
`JitsiStreamBackgroundEffect.ts:423`, a canvas blur only) and are not
reconciled here; tools without an edge-aware filter cut at 0.5 to 0.75 by
the first of them. The readings, with the searches, are in the UI lane's
notes `matte-erosion-precedents-2026-12-22` and
`matte-bounds-measurement-plan-2` (outside the repository).

**Not decided here.** The Blur backdrop's own halo (the backdrop is the
strong blur of the whole frame, the person included). Pull request #728 (a
guided filter), a draft. Limits of the measurement: ten clips of 30 s;
"narrow" is a width in model texels, not hair as such; the panels were
looked at by the UI lane, the coordinator and, for the choice, the
maintainer; none is kept in the repository.

## Amendment, 2026-12-23: the blur backdrop is made without the person (centre-fill)

Status of this amendment: accepted on 2026-12-24. The measured places were
entered on 2026-12-23 and read again by readers who did not write them.
The maintainer, 2026-12-24, asked whether the time the change costs is
accepted (0.3 to 0.5 ms a frame under 배경 흐림, over the bench skill's 3 %
line on three rows, under every budget): "응"; and of the side-by-side
films of the multiclass model's two worst clips (the old build left, this
form right), which they watched: "확인했어 꽤 괜찮네". So the look in
motion was made by a person's eye at speed as well as read by frames.

### What was wrong

Under 배경 흐림 the backdrop is the whole camera frame strongly blurred, the
person included, and the composite shows it outside the matte. The person's
colour is therefore smeared into the background: measured on ten clips and
both models (2026-12-23, the UI lane's tool on `measure/blur-halo`,
9fedf93e), a seen backdrop pixel within 48 px of the person is 0.29 the
person's colour (0.44 in the first 8 px, landscape model, at rest), a glow 30 to 100 px wide, plain
in every unlabelled panel that was read. The amendment of 2026-12-22 moved
the matte's outline inward and closed the composite's own band; it named
this glow as left.

### Decision

Where a frame is composited with 배경 흐림 under a matte and the person is
the camera picture (the states `Covered` and `Holding`, and `NoPerson`,
"show as is" and `NotCovering` when a matte exists), the backdrop is the
strong blur made by CENTRE-FILL:

- The blur's small plane (the frame reduced so that its long side is at
  most 80 texels: sixteenfold at 1280 x 720) gets one weight per texel: 255 minus the mean, over the tile's
  frame pixels, of the matte scaled as the composite scales it (within 1.5
  levels of the mean of the alpha the composite uses, which rounds twice).
- In each of the eight one-axis passes of the four box blurs a tap counts by its own texel's weight,
  and the weight the five taps lack is given to the centre texel's value.
  With every weight full the result is today's strong blur, byte for byte.
- The weights are used as they are: the person is NOT grown before the
  passes. Measured (below): a 3 x 3 minimum of the weights applied once or
  twice (`GROW` 1, 2) was written and measured beside this (`GROW` 0) and
  is not built into the product.

Section 6's cells "person over the blurred camera" and "the person bare
over the blurred camera" (the rows of "show as is" and `NoPerson`), and the
amendment of 2026-12-13's sentence for `NotCovering`, read, where a matte
exists: over the camera picture blurred WITHOUT the person, as above.

Unchanged in how they are made: 흐림 with no matte (the whole frame's strong blur, with the
covers over it); the face-lost strong blur and the blurred person over a
picture (the whole frame's strong blur: there the person is what is
blurred); a face's blur region (it samples the composite, whose pixels beside the
person change); the picture and solid backdrops; every
neutral, freeze and standing-picture rule. No setting and no string is
added.

### What a viewer sees that differs

- Outside the person the backdrop carries much less of the person's colour
  (measured: 0.08 of a seen backdrop pixel within 48 px of the person,
  where it was 0.29; in unlabelled panels a faint tint at most, where
  every panel showed the wide halo before).
- Beside the person a background texel fills the weight its taps lack with
  its own value in every pass, so in principle the background there is
  less blurred, in a band of up to about eight small texels. What was
  measured: 16 to 48 px outside the person the backdrop's mean second
  difference fell to x0.45 and x0.42 of today's (a figure that mixes the
  halo's going with any loss of blur; the first 16 px and beyond 48 px were
  not compared), and the panels' reading names no band for this form.
- Background seen through a hole of the matte that is one or two tiles wide
  (between an arm and the body) is blurred by its tile mean and the
  up-scaling only (a 16 px tile at 720p): less blurred than before. In
  the ten clips the holes were small (at most 2,925 px in one frame on the
  multiclass model, 1,995 on the landscape model), and nearly all of them lay in one clip (frames with a hole of 300 px or
  more: 385 and 84 in that clip on the two models, 1 to 5 in three other
  clips, none in six). Judged on that clip alone, at one place, on four
  frames and both models, in crops at four times the size, unlabelled and
  shuffled: inside the hole this form shows the hole tile's own colour, a
  smooth patch that passes for the thing that is there, where the old
  blur showed its wide mix through the hole as a hard-edged square of a
  colour neither the room's nor the object's; in neither is the background
  sharper than blurred. (The reader took the square for this form before
  the key and was wrong.) Holes in other clips were not looked at: they
  have no still, and reaching them needs a change of the tool and a
  replay for three to five frames a clip, which was not done. At
  every capture size Garim opens it is a reduced picture, never the camera
  picture as it is.
- An area the model half takes (alpha near half) gets a backdrop between
  the old one and its own tile means. A face that counts is covered over
  the composite as before.

### How `GROW` is chosen, and the numbers

The three forms are written in the product's own integer code and measured
by the UI lane's tool calling that code (leak within 48 px, rim fill,
flicker at rest, both models) and read in unlabelled panels; the benches
`composite/720p_blur_soft_edge`, `_square`,
`cover/720p_dental_mask_1_face_bg_blur` and `_close_face_bg_blur` are read
base, change, base in one sitting. A form passes when no row's reading
exceeds its budget in a valid sitting; among passing forms the lowest leak
is taken if its panels show no halo plain to the eye, no hole, ring, block
edge or cut person, and no backdrop inside a matte hole that looks sharper
than blurred; two forms not told apart in panels: the smaller `GROW`. If no
form passes, the blur stays as it was, this amendment's status becomes
rejected with the figures (its text stays), and the maintainer is told
with the numbers.

Measured, 2026-12-23 (the UI lane's tool on `measure/blur-halo`, 8dfea36a,
calling the product code of `measure/blur-centre-fill`, 4ff065d0; ten
clips, two models, 20 runs, 11,489 frames; in every run the tool's own
integer copy of the old blur equals the product's bytes, and the tool's
f64 forms lie within 1.63 levels of the product's `weighted_backdrop` on
every measured frame for each `GROW`). Landscape / multiclass model:

| | today | `GROW` 0 | `GROW` 1 | `GROW` 2 |
| --- | --- | --- | --- | --- |
| seen leak within 48 px | 0.286 / 0.291 | 0.082 / 0.075 | 0.017 / 0.020 | 0.053 / 0.056 |
| leak in the first 8 px (at rest) | 0.436 / 0.448 | 0.117 / 0.108 | 0.087 / 0.100 | 0.263 / 0.278 |
| rim fill (just inside the outline) | 0.323 / 0.295 | 0.093 / 0.079 | 0.156 / 0.148 | 0.365 / 0.327 |
| band beside the person (x today) | 1 | 0.45 / 0.42 | 0.99 / 1.11 | 3.28 / 3.64 |
| lost blur, mean Laplacian (x today) | 1 | 0.52 / 0.50 | 1.17 / 1.28 | 4.11 / 4.46 |
| flicker at rest (x today's 0.085 / 0.102 levels) | 1 | 1.26 / 2.05 | 1.12 / 1.31 | 1.78 / 2.09 |

Panels (32, unlabelled and shuffled; eight read before the key, every cell
of those eight named right): today, the wide halo in every panel; `GROW`
0, crisp with at most a faint tint; in no form is the person cut; `GROW`
1, a narrow soft smear of the person's colour along the outline (5 to 10
px) and once a faint band where a tile row changes; `GROW` 2, a smear of 15
to 25 px with tile-sized patches, in places drawing the eye more than the
old halo. Why growing hurts: a tile whose weight is made zero gives nothing
to its neighbours but keeps its own mean, and a tile the outline crosses
holds the person in its mean; 81 % and 92 % of `GROW` 1's and 2's leak
come from those rim tiles themselves.

By the rule: `GROW` 0. `GROW` 1 has the lowest leak in every band, but
its panels show a smear along the outline (a halo of the rule's kind,
narrower) and a band where a tile row changes (a block edge), and it fills
the rim worse than `GROW` 0; `GROW` 2 shows both more strongly. Neither was
benched in a valid sitting (the valid one read `GROW` 0 alone). `GROW` 0 is
also Volcomix's choice. The product change is written without the growing
code. The rule's hole condition was judged on one clip only (above), and
there this form is the better of the two.

Benches (2026-12-23, one sitting read base, change, base, change, base on
the development Mac, 1-minute load 2.5 to 4.7; no base over a budget; a
first sitting was void, its base having read over a budget under load),
criterion's `time:` estimates in ms, base's three readings then the
change's two:
`composite/720p_blur_soft_edge` 4.94, 4.90, 5.03 against 5.44, 5.27 (budget
6); `_square` 4.91, 4.92, 4.98 against 5.27, 5.41 (budget 6);
`cover/720p_dental_mask_1_face_bg_blur` 9.44, 9.52, 9.45 against 9.83, 9.85
(budget 12.5); `cover/720p_dental_mask_close_face_bg_blur` 29.86, 28.56,
29.68 against 28.98, 29.35 (budget 33; the bases spread 1.3 ms, more than
the change). The tile weights alone: 0.060 and 0.084 ms. So the change
costs 0.30 to 0.52 ms on the composite rows (6 to 11 % of the mean of the
two bases beside each reading) and 0.36 ms on the one-face row (3.8 %),
under every budget (three of the four are proposed budgets). The new rows
`composite/720p_tile_weights` and `_square` get their lines in BUDGETS.md
with the product change.

The flicker in motion (2026-12-23, the macOS lane; release builds of the
development replay at main 74b3a4f0 and at the product branch a0b138af,
배경 흐림, the product's segmenter factory with the multiclass model on
CoreML, real time, the frames sent; the two clips whose flicker at rest
read worst in the tool, x11.2 and x7.7 of today's (0.62 against 0.055 and
0.19 against 0.025 levels; the pooled x2.05 hides a spread from x0.94 to
x11.2 over the ten clips); 30 s each, four valid runs). READ BY FRAMES, NOT
WATCHED AT SPEED: at rest the median frame-to-frame change in strips at the
outline is a few hundredths of a level higher with this form (0.119
against 0.095; 0.227 against 0.175; 0.082 against 0.043; 0.075 against
0.061) and equal further out; frames whose change exceeds one level are
FEWER with this form in every strip (171 / 115, 61 / 42, 100 / 49, 23 / 6,
67 / 36 of about 770: the old halo moves with every small move of the
person); differences amplified 24 and 48 times show no pattern that
repeats or travels along the outline in either build; six consecutive
frames beside the head, enlarged: the old build's dark wedge changes shape
from frame to frame, this form's place is even. Limits: frames, not a film
at speed; two clips, one run each; the replay's path, not Garim's window.
Side-by-side films were kept in scratch for an eye at speed; the
maintainer watched them on 2026-12-24 (status, above).

### Considered

- The normalised form (divide the blurred colour by the blurred weight;
  Knutsson and Westin 1993; Unity PostProcessing `DepthOfField.hlsl`
  @32c31552; Natron ZDefocusCImg @0cb96be1): measured about a quarter lower
  than centre-fill at the same variant and not told apart from it in
  panels. Not taken: centre-fill is the form the comparable projects
  shipped, and a patent the search met (US9311901B2) describes a segmented
  background blurred and divided by the blurred mask; nobody here has
  examined it for either form, and the maintainer was told on 2026-12-23.
- Weights per frame pixel in the downscale, with the matte dilated at matte
  resolution (the tool's "cf-pixel+1", 0.009): a second pass over the
  frame's weights. Not part of this change; a new plan if the tile forms do
  not pass.
- The guided filter of #728 (a draft): it refines the matte's edge to the
  picture. It does not keep the person out of the backdrop and is not an
  alternative to this.
- Leaving the halo (below).

### Precedents, and where they disagree

Read at the sources on 2026-12-22 and 2026-12-23
(two readers' notes of those days hold the files and lines; the pins are
given here):

- Two of seven projects read weight the background blur's taps by "is
  background" and give the missing weight to the centre:
  Volcomix/virtual-background @99dfe4a9 (`backgroundBlurStage.ts`, a
  9-tap separable pass at half resolution, three iterations, the soft mask
  as it is, before the smoothstep its composite applies; no dilation or
  erosion in its pipelines) and obs-backgroundremoval @40e34f2e
  (`kawase_blur.effect`, four taps, with the comment that this prevents the
  halo; the mask is the composite's own, binary at default settings).
- The other five blur the whole frame and accept the halo: Jitsi Meet
  (@d11c9548), TensorFlow.js `drawBokehEffect` (@c731b9eb),
  Linux-Fake-Background-Webcam (@73eb71d9), backscrub (@c003ad71), and
  obs-backgroundremoval's current head (@82f95010), a rewrite whose own
  specification says "The halo around the person is kept."
- Growing the person before the weighted blur: only obs-backgroundremoval
  @40e34f2e offered it, as a user slider ("Mask Expansion", -30 to 30,
  default 0) of 3 x 3 steps at full resolution on the one mask that the
  blur and the composite share; Volcomix has none. NO project read grows a
  mask that only the blur reads, and none grows on a reduced plane. So
  growing had no direct precedent; it was measured as a candidate because
  Garim's tiles are sixteen pixels wide and a border tile's plain mean
  still holds the person, which neither precedent's near-full-resolution
  taps have; the panels told the forms apart and no growing was taken,
  which is Volcomix's choice (soft weights, no growing).
- Garim takes its weights from the matte as the composite scales it
  (obs-backgroundremoval's way: one mask for both), where Volcomix's blur
  reads the mask before its composite's smoothstep.
- Garim differs from both in blurring on a plane reduced sixteenfold with
  eight box passes, so the centre's share compounds over passes; that
  difference is what the measurement covers.
- Not read: Chromium's video effects service (not reachable), GStreamer.

### Costs accepted

With a matte up to 200 ms older than the frame (the rule of 2026-12-20), a
fast move lets the person's colour into the backdrop again where the matte
lags, as the composite's edge lags today. Otherwise stated under "What a viewer sees that differs"; the flicker at rest of the
multiclass model read higher in the tool's forms (under half a level of
255; with the product's code x2.05 of today's 0.102 levels) and is looked
at in motion before the change merges. The time each bench row gains is
under "How `GROW` is chosen, and the numbers". What remains of the leak
(0.08) could be lowered only by another fill for a zero-weight tile (the
mean of its weighted neighbours, as the normalised form does: the tool's
`nc-tile+1` read 0.026 with rim fill 0.029 on the landscape model); that is the normalised form
and is not pursued here.

(Entered by the coordinator. The figures and the panels' reading were
reported to the maintainer on 2026-12-23, with where the panels are kept
(scratch: they show real people and enter no repository).
Wording to be reviewed by the maintainer.)

## B. `docs/adr/0019-where-the-host-finds-its-runtime-and-model.md`: a new section after "Amendment, 2026-12-11: the background model (ADR-0028)"

## Amendment, 2026-12-14: the second background model (ADR-0028)

The multiclass selfie segmenter that ADR-0028's amendment of 2026-12-14 adds lies beside the other models, at `models/selfie_multiclass/`, and is refused before use when its hash differs from the one compiled in from `models/MANIFEST.toml`. It is optional in a way the landscape file is not: where it is missing, or refused, or the provider cannot run it, the landscape model runs and nothing is reported to the user; the window's refusal of 흐림 and 이미지 stays tied to the landscape file alone. The Windows packaging and the release archives carry the file from the change that adds it, since they carry every model of the manifest; the macOS bundle carries it from the change that names it in the bundle's list. Only the macOS installation layout offers the file to the pipeline until a provider is wired on another system: elsewhere the file is carried and not read. Where the layout offers the file and the file is there, the self-check checks it as it checks the landscape file (its hash and that it loads): a file that is found and refused fails the self-check, although at run time the same fault only leaves the landscape model running.

Accepted with ADR-0028's amendment of 2026-12-14 (maintainer, 2026-12-14; "응 좋아 이렇게 하면 됨").

**What the maintainer saw, and what is still owed (2026-12-15).** The maintainer did not sit through the run on the test build; asked for a video instead, they were sent five look-only videos of the product's sent frames across the switch (their own recording at 10 fps, warm and with Garim's cache entry removed, and a benchmark clip at 30 fps; made by `replay_measure --multiclass` with a build running, so the times in them are longer than the measured ones; a truly cold start cannot be shown that way) and answered: "응 이정도면 괜찮네 진행해". The switch's look is accepted on that. Not taken, because each needs a person at the window, and left to be seen in use: the closing line's counts, `drop_ms`, the memory after the effect is switched off or the loop stops, the next wake's `after_ms`, and the picture in a real call app.

