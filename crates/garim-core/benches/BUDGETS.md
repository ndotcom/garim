# Hot-path benchmark budgets

`engineering.md` asks for a budget for every hot-path benchmark. This file
does not meet that rule yet. Only the budgets in the first table have a source and are set
below; every other row reads "not set". What is missing is a split of the
frame period per stage. That split is for the maintainer to decide. On
macOS the reference machine is an Apple M1 (maintainer, 2026-12-04), the
machine the "M1 median" column was measured on, so for macOS the figures
here are measurements on the reference machine. On Windows and Linux the
reference is a 2018-class laptop CPU, which nobody has measured. Rows are
not given invented numbers in the meantime. One open finding is recorded
against the 720p30 target: `detect_720p` took 17.3 ms in track A2's run
(criterion's `time:` figure) and had a median of 17.4 ms in the run below,
both under load on an Apple M1, the macOS reference machine. That is more
than half of one 33.3 ms frame period, for one stage alone. The inference
thread with two masked faces is, by addition, about 17.4 + 2 x 5.75 =
about 28.9 ms (`detect_720p` under load, then per face one
`landmarks/run` of round 2, which includes its crop), under 33.3 ms by
about 4 ms. It is not
measured as one: the replay tool prints no per-stage times, and that
measurement is owed. What was measured (replay tool, release build, hold
on, 2026-12-09, commit `1e9804c`): from delivery to send with two masked
faces, a median of 37.4 ms and 40.8 ms on two clips at a load of 3 to 4,
every frame sent, none late; under a load of 11 to 18, about half the
frames of one such clip did not reach the detector (470 of 1050) and what
was sent stayed covered.

## Budgets that are set

| Budget | Applies to | Source |
| --- | --- | --- |
| 33.3 ms | Any stage that runs on one thread once per frame: a ceiling, not a share | The 720p30 target in `CLAUDE.md` (one frame period at 30 fps) |
| 2 ms | `cover/720p_mask_1_face`, `cover/720p_emoji_1_face` | Track A3.2's measurement (rows below): the higher median after the row-span change (1.76 ms), rounded up. Provisional until the quiet-machine measurement |
| 4 ms | `cover/720p_mask_8_faces`, `cover/720p_emoji_8_faces` | Same, 3.32 ms rounded up |
| 10 ms | `cover/720p_mask_1_face_full_frame`, `cover/720p_emoji_1_face_full_frame` | Same, 9.17 ms rounded up; a close face is the realistic worst case of the artwork styles |
| 7 ms | `cover/720p_dental_mask_1_face` | Round 2 (rows below): the median at commit `1e9804c` on the M1, release, at the load printed with it: 5.74 ms. Like every line below it to `cover/720p_blur_region_8_large_overlapping`: about a fifth above the round 2 median, rounded (to a whole or half millisecond; under 2 ms, to two figures), as the artwork lines stand above theirs. Set by the coordinator: the maintainer delegated the dental mask's lines on 2026-12-09 ("measured again on the M1 and new lines set by the coordinator, reported"; answered "전부 추천") |
| 13 ms | `cover/720p_dental_mask_2_faces` | Same, 10.9 ms |
| 30 ms | `cover/720p_dental_mask_close_face` | Same, 26.4 ms: a face at about 16 cm; kept under the 33.3 ms ceiling, so about 14 % above the median. The maintainer accepted the cost of a very near face as a known limit ("1. 1 2. 1", 2026-12-09) |
| 7 ms | `landmarks/run` | Same, 5.75 ms: one landmark run; two faces run two. Provisional: its command ran at a load of 3.72 to 4.30; to be read again on a quiet machine |
| 1.1 ms | `cover/720p_mask_hold_1_face_live_kept` | Same, 0.879 ms |
| 0.35 ms | `cover/720p_stand` | Same, 0.249 ms |
| 0.6 ms | `cover/720p_blur_region_far_face` | Same, 0.470 ms |
| 1.1 ms | `cover/720p_blur_region_1_face` | Same, 0.880 ms |
| 3.5 ms | `cover/720p_blur_region_close_face` | Same, 2.81 ms |
| 14 ms | `cover/720p_blur_region_8_large_overlapping` | Same, 11.5 ms |
| 11.1 ms | `capture/publish_nv12_1280x720` | `docs/roadmap.md`, section 9, the entry for A6 task 1 ("far under the 11.1 ms budget"). The criterion, a median under a third of a 30 fps frame period on the development Mac, was set in track A6's plan |
| 7 ms | `cover/720p_three_panel_mask_1_face` | The dental mask's line (ADR-0025, amendment of 2026-12-13: the three-panel shape takes the dental budgets unless its median exceeds the dental shape's in the same rounds by more than the spread between rounds). The shape with its ear cords, its seat raised by 0.97 cm (ADR-0025, amendment of 2026-12-18). Median of five rounds, 2026-12-18, commit `915551e7`, release, the M1, nobody else compiling and no ffmpeg seen before any round (1-minute load 7.25 at the first round's start, 4.50 at the last's end, from other sessions' processes): 4.36 ms (round estimates 4.40, 4.37, 4.35, 4.33, 4.36); `cover/720p_dental_mask_1_face` in the same rounds 4.24 ms (4.26, 4.24, 4.20, 4.20, 4.61). In the same rounds, the same code with the mesh of 2026-12-13 (`mesh.rs` of the seat before the amendment): 4.49 ms (dental 4.39 ms) |
| 13 ms | `cover/720p_three_panel_mask_2_faces` | Same rounds: 9.20 ms (9.47, 9.19, 9.63, 9.18, 9.20); dental 8.84 ms (10.23, 8.84, 8.83, 8.82, 8.91). With the mesh of 2026-12-13: 9.49 ms (dental 8.92 ms) |
| 30 ms | `cover/720p_three_panel_mask_close_face` | Same rounds: 21.87 ms (22.25, 21.73, 22.14, 21.87, 21.75); dental 23.45 ms (23.45, 23.19, 24.00, 23.11, 23.47). With the mesh of 2026-12-13: 19.88 ms (dental 23.35 ms): the raised seat costs about 2 ms at a face of 16 cm, under the dental shape's figure and the line |
| 0.19 ms | `matte_plane/chain` at 256x144 (`cargo bench -p garim-app --bench matte_plane`) | The whole plane work of one matte step on the landscape model (clean, close, erode, blur, smoothstep to u8; ADR-0028's amendment of 2026-12-22): the M1 median 0.157 ms at merge commit `e2f8a795`'s plane code, about a fifth above it. Provisional: not a quiet machine (load 20 just before, 7.9 just after; a run at load 5 to 9 agreed within 2 %). Before that change the step's plane work was the blur and the smoothstep: about 0.055 ms |
| 0.33 ms | `matte_plane/chain` at 256x256 | Same for the multiclass model: median 0.271 ms (before: about 0.093 ms). Provisional, the same run |
| 0.08 ms | `composite/720p_tile_weights` (`cargo bench -p garim-render --bench cover -- composite/720p_tile_weights`) | The blur backdrop's tile weights filled from the landscape model's matte for a 1280 x 720 frame (80 x 45 tiles, each the exact mean of the matte as the composite scales it; ADR-0028's amendment of 2026-12-23): the M1 reading 0.060 ms, about a third above it. Provisional: read on a Mac at load 2.5 to 4.7 |
| 0.11 ms | `composite/720p_tile_weights_square` | Same for the multiclass model's 256 x 256 matte: 0.084 ms. Provisional, the same sitting |

The 2, 4 and 10 ms lines are the flat mask's and the emoji's; they do not
bind the dental mask, which has its own lines above (the maintainer, "전부
추천", 2026-12-09). Round 2 read the flat `cover/720p_mask_8_faces` at
2.81 ms, under its 4 ms line (round 1's 4.80 ms was the load), and
`cover/720p_mask_1_face` at 1.44 ms.

A recorded exception: `cover/720p_dental_mask_2_close_faces`, 55.6 ms in
round 2, is over the 33.3 ms ceiling: two faces both at about 16 cm. The
maintainer accepted it as a known limit of 0.1.0 ("전부 추천", 2026-12-09,
to "two faces both at about 16 cm, 56 ms, the picture stutters: a known
limit"). It has no line; a median above 60 ms is reported as a slowdown.

## What "regresses a budget" means

A median above a budget, where a budget is set. That blocks a merge until
the user decides (`engineering.md`). For a row without a budget, a `/bench`
comparison against the merge base that shows criterion's "Performance has
regressed" is reported as a slowdown, not as a budget breach. On a loaded
machine criterion reports changes of several percent between two runs of
the same code: two runs of `policy_update/faces_8` on the same commit,
minutes apart, differed by +7% with "Performance has regressed". Compare on
a quiet machine, or repeat the run before calling a slowdown.

## Machine and conditions

- Apple MacBook Air (`MacBookAir10,1`), Apple M1, 8 cores (4 performance,
  4 efficiency), 16 GB, macOS 26.6.2 (build 25G83), on AC power.
- Measured on 2026-11-30 at commit `b640cb6`; the `garim-core` rows with the
  benchmark this file was added with.
- The `cover/*` rows (`garim-render`): measured on 2026-12-01 on base
  commit `3ae1197` with track A3.1's uncommitted changes, under the load
  given per row.
- Under load: the machine was in use, with other builds, a backup and a
  remote-desktop session running. The load averages (1, 5 and 15 minutes)
  from `uptime` just before and just after each run are given per row. A
  measurement on a quiet machine is still owed; figures taken under load
  overstate the times.
- Round 1, 2026-12-09, commit `1e9804c`: the dental mask's, the hold's,
  the landmark, gate and pose rows, under load (1-minute load 4.7 to 8.3).
  Its figures are not entered in the rows; round 2 replaces them.
- Round 2, 2026-12-09, commit `1e9804c`, 15:52 to 15:59 KST: an idle
  window arranged by the coordinator, in which other sessions held all
  builds; nothing compiled. 1-minute load 2.75 at the start (the
  `cover/*` command), 3.6 to 5.5 during the later commands; the load
  before / after each command is given per row. Figures read from
  `median.point_estimate`.
- `segment_input/720p`, 2026-12-11, 11:30 to 11:31 KST, commit `2303a67`
  plus this bench: three runs (A, B, C) of
  `cargo bench -p garim-vision --bench vision -- 'segment_input|preprocess/720p'`,
  under load (1-minute load 5.76 to 7.30); the load before / after each
  run is given in the row. Control `preprocess/720p` in the same runs:
  A 0.887, B 0.852, C 0.877 ms. Figures read from `median.point_estimate`.
- Criterion's defaults (100 samples, 3 s warm-up, 5 s measurement).
- The "M1 median" column is criterion's median of the per-iteration times
  of the samples, `median.point_estimate` in
  `target/criterion/<group>/<bench>/new/estimates.json`, in nanoseconds
  there. It is not the middle figure of criterion's `time:` line, which is
  the slope estimate (or the mean when criterion fits no slope).
- 2018-class laptop (the Windows and Linux reference): not measured.

## Rows

| Bench id | Input | Budget | M1 median | Load before / after | 2018 laptop (Windows, Linux) |
| --- | --- | --- | --- | --- | --- |
| `capture/publish_nv12_1280x720` | Fake NV12 1280x720 into a pool slot, take, drop | 11.1 ms | 0.162 to 0.163 ms (runs A, B, C) | see the capture runs below | not measured |
| `capture/publish_uyvy_1280x720` | Same, UYVY | not set | 0.304 to 0.331 ms (A 0.304, B 0.317, C 0.331) | same | not measured |
| `capture/publish_yuy2_1280x720` | Same, YUY2 | not set | 0.303 to 0.972 ms (A 0.303, B 0.972, C 0.317) | same | not measured |
| `capture/publish_nv12_1280x960_cropped` | Fake NV12 1280x960 cropped to 1280x720 | not set | 0.211 to 0.505 ms (A 0.326, B 0.505, C 0.211) | same | not measured |
| `preprocess/720p` | Gradient BGRA 1280x720 into the detector's input | not set | 0.994 ms | 11.09 13.48 11.70 / 9.16 12.58 11.50 | not measured |
| `preprocess/1080p` | Gradient BGRA 1920x1080; off the 720p30 path | not set | 1.93 ms | same run | not measured |
| `decode_nms/blank` | Decoding outputs with no prior above the threshold | not set | 0.080 ms | same run | not measured |
| `decode_nms/8400_overlapping` | Every prior above the threshold, all boxes overlapping | not set | 0.228 ms | same run | not measured |
| `track_update/max_faces` | 32 detections, alternating between two positions | not set | 0.053 ms | same run | not measured |
| `track_update/max_faces_and_tentatives` | The tracker at its bound (#38): 32 reported and 32 tentative tracks; 32 detections alternate between the reported set (0.9) and the tentative set (0.35), so each frame associates 64 tracks and holds the other set. Same run, `track_update/max_faces`: 0.0532 ms (0.0530 ms before the tentative tracks, on `4788f098`, load after 3.44 4.31 9.72) | not set | 0.140 ms (2026-12-27, 08:02 KST, `4788f098` with the change uncommitted) | 4.85 5.03 8.12 / 5.33 5.14 8.07 | not measured |
| `detect_720p` | One whole YuNet detect on a gradient 1280x720 frame, ONNX Runtime on the CPU | not set | 17.4 ms | same run | not measured |
| `segment_input/720p` | 1280x720 BGRA to the segmenter's 256x144x3 f32 (ADR-0028: on the inference thread while the background effect is on) | not set | 0.558 to 0.562 ms (A 0.558, B 0.562, C 0.562), 2026-12-11, `2303a67`. Provisional: its runs were at a 1-minute load of 5.76 to 7.30; to be read again on a quiet machine | A 7.30 6.11 7.58 / 6.11 5.93 7.48; B 5.86 5.88 7.45 / 6.08 5.95 7.43; C 5.76 5.89 7.40 / 6.77 6.07 7.41 | not measured |
| `segment_input/720p_multiclass` (same bench, `-- 'segment_input/\|person_weights/'`) | 1280x720 BGRA to the multiclass segmenter's 256x256x3 f32 in [-1, 1] (`segmenter_input_for`, ADR-0028's amendment of 2026-12-14), into a box of `SEGMENT_MAX_INPUT_LEN`; on the inference thread, not in the cover path. 1.78 times the landscape input's pixels. Same rounds, `segment_input/720p`: `time:` 0.525, 0.520, 0.791 ms (the third disturbed), median of the third 0.544 ms | 1.2 ms (the closed design of 2026-12-14) | 0.982 ms (median of the third of three rounds, 2026-12-14, 08:08 to 08:10 KST, `fb5538f` with the benches uncommitted); `time:` 0.947, 0.952, 0.983 ms. Provisional: measured at 1-minute loads of 5.7 to 9.9; to be read again on a quiet machine | 9.86 7.95 5.81 / 6.36 7.36 5.73; 6.17 7.30 5.72 / 7.08 7.34 5.81; 7.08 7.34 5.81 / 6.76 7.26 5.84 | not measured |
| `person_weights/256x256` (same bench) | The multiclass segmenter's reduction of six logits a pixel to one person weight, `1 - softmax(logits)[0]` with the pixel's maximum subtracted first (`hooks::person_weights`), over 65,536 pixels of synthetic logits in -2.4 to 4.2; on the matte thread after the run, not in the cover path | 3.0 ms (the closed design of 2026-12-14) | 0.820 ms (same rounds; median of the third); `time:` 0.822, 0.897, 0.834 ms. Provisional: measured at 1-minute loads of 5.7 to 9.9; to be read again on a quiet machine | same rounds | not measured |
| `policy_update/faces_1` | `CoverPolicy::update`, 1 face detected again, equal stamps | not set | 0.172 µs | 9.16 12.58 11.50 / 8.99 12.03 11.37 | not measured |
| `policy_update/faces_8` | Same, 8 faces | not set | 0.331 µs | same run | not measured |
| `policy_update/faces_32` | Same, 32 faces | not set | 1.36 µs | same run | not measured |
| `policy_update/full_table` | 64 records full, a newcomer refused every frame | not set | 4.38 µs | same run | not measured |
| `policy_update/mask_hold_2` | `CoverPolicy::observe` then `Observed::plan` (the health-mask style), 2 faces masked, detected again with equal stamps, every target answered ready | not set | Round 2: 0.490 µs (median, 2026-12-09, `1e9804c`). Earlier: 0.534 to 0.568 µs (three rounds alternating with the base, 2026-12-05, on `9446c2f` with the hold's uncommitted change, under load) | Round 2: 4.30 3.77 4.75 / 5.53 4.08 4.83. Earlier: 6.08 6.87 8.42 / 8.67 7.92 8.42 | not measured |
| `policy_update/mask_hold_2_posed` | As `mask_hold_2`, with a pose given for each slot to `Observed::plan_with_poses`, so both are stored in the plan (the D5 hand-off, ADR-0025 s.2) | not set | Round 2: 0.492 µs (median, 2026-12-09, `1e9804c`). Earlier: 0.495 µs; `mask_hold_2` in the same run 0.499 µs (recorded before the change: 0.534 to 0.568 µs). One run, 2026-12-07, under load: another worker's `cargo bench -p garim-render` ran at the same time | Round 2: 4.30 3.77 4.75 / 5.53 4.08 4.83. Earlier: 6.15 7.42 7.50 / 5.70 7.13 7.39 | not measured |
| `policy_update/*`, with the hold's change | The four rows above, benched alternately on the base (`ac24b3f`, policy code identical to `9446c2f`) and on the hold's change, three rounds, `--warm-up-time 2 --measurement-time 6`, 2026-12-05. Base, rounds 1 to 3: `faces_1` 0.258, 0.262, 0.282 µs; `faces_8` 0.759, 0.820, 0.781 µs; `faces_32` 2.86, 3.14, 3.04 µs; `full_table` 4.56, 4.77, 4.88 µs. Change: `faces_1` 0.288, 0.309, 0.307 µs; `faces_8` 0.877, 1.19, 1.01 µs; `faces_32` 3.33, 3.54, 3.95 µs (+13 to +30 %); `full_table` 4.53, 4.82, 4.58 µs (no change). Cause as measured: none of four single differences from the change, each benched alternately against the base (a 3 KB table inline in `CoverPolicy`, the hold field with its test in `update`, the `enumerate` loops with the clear helper, a second caller of the shared steps), reproduced it alone; it is not found | not set | see the input column | 6.08 6.87 8.42 / 8.67 7.92 8.42 | not measured |
| `compose/720p_fake_cover` | `compose` with a `Covered` plan made by the policy and `FakeCover::marker`, 1280x720 BGRA | not set | 4.63 ms | same run | not measured |
| `cover/720p_whole_face_1_face` | `FrameCover::cover` through `run_cover`, pattern 1280x720, `Covered`, one 300x360 fill. Removed with the style 얼굴 전체; `fill` stays measured by `cover/720p_whole_frame_solid` | not set | 0.286 ms | 9.12 4.98 4.47 / 5.76 4.80 4.44 | not measured |
| `cover/720p_whole_face_8_faces` | Same, eight 150x180 fills. Removed with the style 얼굴 전체; `fill` stays measured by `cover/720p_whole_frame_solid` | not set | 0.288 ms | same run | not measured |
| `cover/720p_mosaic_1_face` | `FrameCover::cover` through `run_cover`, pattern 1280x720, `Covered`, one 300x360 mosaic at 보통 | not set | 0.379 ms | same run | not measured |
| `cover/720p_mosaic_8_faces` | Same, eight 150x180 mosaics | not set | 0.510 ms | same run | not measured |
| `cover/720p_mosaic_64_overlapping` | Same, 64 overlapping 600x600 mosaics | not set | 12.5 ms | same run | not measured |
| `cover/720p_strong_blur` | `FaceNotFound(StrongBlur)` | not set | 3.55 ms | same run | not measured |
| `cover/720p_pass_through` | `NoPerson`, the camera picture copied | not set | 0.270 ms | same run | not measured |
| `cover/720p_mosaic_64_full_frame` | Worst case: `Holding`, 잘게, 64 regions of the whole frame less a 1 px border (none touches a corner) | not set | 29.0 ms | 2.93 3.87 4.38 / 3.84 4.01 4.42 | not measured |
| `cover/1080p_mosaic_64_full_frame` | Same at 1920x1080 | not set | 64.6 ms | same run | not measured |
| `cover/720p_mask_1_face` | `Covered`, 마스크, one 300x360 region with a track and eyes turned about 20 degrees, 512x512 synthetic artwork | 2 ms | Round 2: 1.44 ms (median, 2026-12-09, `1e9804c`). Earlier: 1.76 ms (C); 11.7 ms (B, earlier drawing loop); 0.286 ms with the plain fill | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: see the A3.2 runs below | not measured |
| `cover/720p_mask_8_faces` | Same, eight 150x180 regions | 4 ms | Round 2: 2.81 ms (median, 2026-12-09, `1e9804c`). Earlier: 3.32 ms (C); 23.2 ms (B); 0.295 ms plain fill | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same | not measured |
| `cover/720p_mask_1_face_full_frame` | Same, one 1100x700 region | 10 ms | 9.17 ms (C); 62.8 ms (B) | same | not measured |
| `cover/720p_mask_64_full_frame` | Worst case: 64 regions of the whole frame less a 1 px border, turned | not set | 601 ms (C, 10 samples); 1230 ms (B); 897 ms (A); 4.51 ms plain fill | same | not measured |
| `cover/720p_emoji_1_face` | As `720p_mask_1_face`, 이모지 | 2 ms | 1.73 ms (C); 5.74 ms (B) | same | not measured |
| `cover/720p_emoji_8_faces` | As `720p_mask_8_faces`, 이모지 | 4 ms | 2.93 ms (C); 14.1 ms (B) | same | not measured |
| `cover/720p_emoji_1_face_full_frame` | As `720p_mask_1_face_full_frame`, 이모지 | 10 ms | 8.80 ms (C); 28.3 ms (B) | same | not measured |
| `cover/720p_emoji_64_full_frame` | As `720p_mask_64_full_frame`, 이모지 | not set | 589 ms (C, 10 samples); 1004 ms (B); 897 ms (A) | same | not measured |
| `cover/720p_whole_frame_solid` | `FaceNotFound(WholeFrameCover)`, pure black over 1280x720 | not set | 0.066 ms (one loaded run) | 9.98 11.45 15.30, 2026-12-02 | not measured |
| `cover/720p_background_picture_no_matte` | The background effect 이미지 with no matte under `NoPerson`, a fitted 1280x720 picture copied alone (re-measured when the bench next runs) | not set | 0.236 ms (one loaded run) | same run | not measured |
| `cover/720p_mosaic_1_face_kept` | As `720p_mosaic_1_face` with `keep_covered` on and the region detected (eyes turned, no artwork drawn for 모자이크), so each call also copies the 1280x720 output into the kept frame. Same run: `720p_mosaic_1_face` (`keep_covered` off) 0.381 ms, `720p_freeze` 0.275 ms; again, 2026-12-11: `_kept` 0.669 ms, `720p_mosaic_1_face` 0.383 ms, `720p_freeze` 0.274 ms (load 5.38 9.82 7.66 / 5.10 9.32 7.55). Base before the style was removed (`2ee3fa3`, 2026-12-11): `720p_whole_face_1_face_kept` (the old row, measured before removal) 0.348 ms, `720p_freeze` 0.262 ms (load 4.94 3.91 3.71 / 5.65 5.65 4.56). Earlier, as `720p_whole_face_1_face_kept`: 0.328 ms (one loaded run, load 4.33 4.76 5.04 / 5.47 5.23 5.21, 2026-12-02), `720p_whole_face_1_face` 0.266 ms | not set | 0.547 ms (median, 2026-12-11, on the change that removed the style 얼굴 전체, base `2ee3fa3`, one loaded run) | 27.14 13.75 8.23 / 5.91 10.07 7.72, 2026-12-11 | not measured |
| `cover/720p_freeze` | `FaceNotFound(Freeze)` with a kept frame of the same generation and time: the kept 1280x720 frame copied row by row. Same run: `720p_whole_frame_solid` 0.064 ms | not set | 0.254 ms (one loaded run) | same run | not measured |
| `cover/fit_1080p_picture_to_720p` | `FittedPicture::fit`, synthetic 1920x1080 picture to 1280x720; off the frame path, once per cover factory (10 samples) | not set | 5.38 ms (one loaded run) | same run | not measured |
| `cover/720p_blur_region_far_face` | The health-mask style with `mask_hold` on: `Covered`, one 128x128 `Blur` region (a far face: the strong blur's floor, sigma about 45 px, source about 400x400). Includes the copy of the camera picture under the regions | 0.6 ms | Round 2: 0.470 ms (median, 2026-12-09, `1e9804c`). Earlier: 0.841 ms (one loaded run, 2026-12-05) | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: 7.40 7.07 7.74 / 7.14 7.10 7.71 | not measured |
| `cover/720p_blur_region_1_face` | Same, one 300x360 `Blur` region (a typical face; sigma 54 px) | 1.1 ms | Round 2: 0.880 ms (median, 2026-12-09, `1e9804c`). Earlier: 1.39 ms (same run) | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same run | not measured |
| `cover/720p_blur_region_close_face` | Same, one 1100x700 `Blur` region (a close face; sigma 165 px, the source the whole frame) | 3.5 ms | Round 2: 2.81 ms (median, 2026-12-09, `1e9804c`). Earlier: 3.69 ms (same run) | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same run | not measured |
| `cover/720p_blur_region_8_large_overlapping` | Same, eight overlapping 600x600 `Blur` regions, each source most of the frame: about one read of the frame per region (the design's stated cost of several large held regions) | 14 ms | Round 2: 11.5 ms (median, 2026-12-09, `1e9804c`). Earlier: 15.3 ms (same run) | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same run | not measured |
| `cover/720p_mask_hold_1_face_live_kept` | Same, one 300x360 `Mask` region (blurred until the mask drawing exists), no stand request: drawn and copied into the kept frame on every call | 1.1 ms | Round 2: 0.879 ms (median, 2026-12-09, `1e9804c`). Earlier: 1.45 ms (same run) | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same run | not measured |
| `cover/720p_stand` | Same plan with a stand request on a kept frame of the same time: the kept 1280x720 frame copied row by row. Same run: `720p_freeze` 0.352 ms, `720p_whole_face_1_face_kept` 0.626 ms | 0.35 ms | Round 2: 0.249 ms (median, 2026-12-09, `1e9804c`). Earlier: 0.333 ms (same run) | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same run | not measured |
| `cover/*` with `mask_hold` off, with the hold's render change | Base `4276b22` (exported to scratch, its own target dir) and the change, alternated, `--warm-up-time 1 --measurement-time 3`, 2026-12-05, under load. Rounds 1 and 2, base then change: `whole_face_1_face` 297, 364 / 300, 316 µs; `whole_face_1_face_kept` 369, 412 / 395, 490 µs; `freeze` 284, 315 / 292, 295 µs; `mosaic_1_face` 414, 419 / 566, 497 µs; `strong_blur` 3.74, 4.23 / 4.05, 3.97 ms; `pass_through` 298, 322 / 337, 303 µs; `mask_1_face` 1.61, 2.12 / 1.75, 1.79 ms. Rounds 3 and 4 (`--measurement-time 8`): `whole_face_1_face_kept` 465, 390 / 427, 513 µs; `mosaic_1_face` 467, 420 / 418, 542 µs. Six tight alternations of `mosaic_1_face` (the two binaries run directly): base 453, 395, 400, 391, 489, 569 µs; change 528, 406, 386, 571, 473, 536 µs; minimums 391 and 386 µs. No difference above the noise; to be repeated on a quiet machine (`whole_face_*` rows: removed with the style) | not set | see the input column | 5.33 8.62 8.56 to 7.29 (1 min) | not measured |
| `mask_draw/720p_near_face` (`garim-render`, `cargo bench -p garim-render --features test-hooks --bench cover -- mask_draw`) | The 3D mask's prepare and draw (`hooks::MaskBench`) on the synthetic mask subdivided to 4,096 triangles (no drawing of a face), frontal at 22 cm: about the 38,000 pixels of a near face, over the 1280x720 pattern; cords included. `mask_draw/720p_near_face_no_cords`: the same without the cords. All `mask_draw/*` rows were measured under the stated load: they are to be measured again on an idle machine, and again with the real mesh (with the asset's slice), before any of them serves as a baseline | not set | Round 2: 4.06 ms; `720p_near_face_no_cords` 3.78 ms (medians, 2026-12-09, `1e9804c`). Earlier: Median of three runs, default options, on the development Mac above (Apple M1); criterion's middle `time:` estimates 4.0904, 4.0740, 4.1211 ms: 4.09 ms. `720p_near_face_no_cords`: 3.8267, 3.8293, 3.8548 ms: 3.83 ms, so the cords take about 0.26 ms. Before the triangle set-up and the shading hoist (one run, load 1.94 at its start, 3.83 at its end): 4.51 ms, without cords 4.22 ms. A `sample` profile after: the draw's own loop (shading, blend, cords) 56 %, `rasterise_triangle` 22 %, `resolve_set_up` 19 %, the set-up 1.5 % | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: Not idle: other sessions kept the 1-minute load near 4 for the 25 minutes waited. Runs 1 to 3 started at 4.46, 6.23 and 5.28 and ended at 6.23, 5.28 and 5.24 (1-minute load), 2026-12-07, base `225cea9` with D4 uncommitted | not measured |
| `mask_draw/720p_two_near_faces` (same bench) | Same, two near faces at x = -8 and 8 cm | not set | Round 2: 8.85 ms (median, 2026-12-09, `1e9804c`). Earlier: 8.3895, 8.3997, 8.3884 ms: 8.39 ms (before: 9.13 ms) | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: same runs | not measured |
| `mask_draw/720p_close_face` (same bench) | Same, frontal at 8.6 cm: about 250,000 pixels | not set | Round 2: 19.0 ms (median, 2026-12-09, `1e9804c`). Earlier: 19.099, 19.110, 19.201 ms: 19.1 ms (before: 21.6 ms) | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: same runs | not measured |
| `mask_draw/720p_turned_60` (same bench) | Same as the near face, turned 60 degrees about the vertical axis | not set | Round 2: 4.73 ms (median, 2026-12-09, `1e9804c`). Earlier: 4.7581, 4.7676, 4.7719 ms: 4.77 ms (before: 5.18 ms) | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: same runs | not measured |
| `mask_draw/720p_close_face_no_cords` (same bench) | Same as the close face, without the cords | not set | Round 2: 19.3 ms (median, 2026-12-09, `1e9804c`). Earlier: 18.6 ms (one run, after the change below the near-face row; same run: close face with cords 19.3 ms, so the cords take about 0.74 ms, 4 %; near face 4.24 ms, without cords 3.87 ms) | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: 2.96 3.77 4.00 at its start, 2.79 3.54 3.89 at its end, 2026-12-07 | not measured |
| `mask_draw/720p_near_face_dental` (same bench) | The prepare and draw (`hooks::MaskBench::dental`) on the dental mask (`MaskShape::dental()`: 475 vertices, 864 triangles, its maps and four cords), frontal at 36.5 cm: 38,000 fully covered pixels or so (35 cm: 41,422; 38 cm: 34,489), over the 1280x720 pattern | not set | 4.50 ms (median of five quiet rounds, 2026-12-13, base `5d71a12` with the resampled mesh uncommitted, release, the M1, no other build or test runner seen before or after any round; round estimates 3.90, 4.21, 4.82, 4.50, 4.77). Round 2, on the earlier mesh (2,415 vertices, 4,624 triangles): 4.81 ms (median, 2026-12-09, `1e9804c`). Earlier: 5.27 ms (one run under load; to be re-measured idle); criterion's `time:` line 5.2163 / 5.2718 / 5.3329 ms. Same run, the synthetic rows: near face 4.28 ms, two near faces 8.80 ms, close face 19.9 ms, turned 60 4.94 ms, near face without cords 4.05 ms, close face without cords 50.2 ms (44.6 to 56.0: disturbed by the load) | 7.43 8.75 12.14 at the first round's start / 3.39 4.85 8.76 at the last's end. Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: Not idle: other sessions and another worker's build kept the 1-minute load near 6 to 7 (6.09 7.13 7.36 at the start, 5.84 7.24 7.43 at the end), 2026-12-07, the merge of `origin/main` (`c87140d`) into #452's branch, uncommitted; to be re-measured idle | not measured |
| `mask_draw/720p_two_near_faces_dental` (same bench) | Same, two near faces at x = -11 and 11 cm | not set | Round 2: 10.4 ms (median, 2026-12-09, `1e9804c`). Earlier: 11.2 ms (same run, under load; to be re-measured idle); `time:` 10.991 / 11.176 / 11.426 ms | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: same run | not measured |
| `mask_draw/720p_close_face_dental` (same bench) | Same, frontal at 16 cm (the canonical origin's distance): a face that fills the frame's height, 244,648 fully covered pixels. The synthetic `720p_close_face` row is at another distance (8.6 cm, its own mesh's), chosen for about the same pixels | not set | Round 2: 25.2 ms (median, 2026-12-09, `1e9804c`). Earlier: 33.6 ms (same run, under load; to be re-measured idle); `time:` 32.118 / 33.608 / 35.243 ms | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: same run | not measured |
| `mask_draw/720p_turned_60_dental` (same bench) | Same as the near face, turned 60 degrees about the vertical axis | not set | Round 2: 4.63 ms (median, 2026-12-09, `1e9804c`). Earlier: 6.35 ms (same run, under load; to be re-measured idle); `time:` 6.1910 / 6.3537 / 6.5221 ms | Round 2: 3.61 3.64 4.97 / 3.72 3.72 4.84. Earlier: same run | not measured |
| `cover/720p_dental_mask_1_face` (`garim-render`, `cargo bench -p garim-render --bench cover -- cover/720p_dental_mask`) | `FrameCover::cover` through `run_cover` with the hold and the dental shape (`with_mask(MaskShape::dental())`): one 300x360 `Mask` region with its pose, frontal at 36.5 cm (the `mask_draw/720p_near_face_dental` pose), over the 1280x720 pattern; every step of a live frame: the picture copied, the mask prepared and drawn, the frame kept | 7 ms | 4.24 ms (median of five quiet rounds, 2026-12-13, base `5d71a12` with the resampled mesh uncommitted, release, the M1, no other build or test runner seen before or after any round; round estimates 4.24, 4.21, 4.24, 4.56, 4.25; `cover/720p_three_panel_mask_1_face` in the same rounds 4.59 ms). Round 2, on the earlier mesh (2,415 vertices, 4,624 triangles): 5.74 ms (median, 2026-12-09, `1e9804c`). Earlier: Median of three runs, default options, Apple M1; criterion's middle `time:` estimates 5.1648, 5.5069, 5.2266 ms: 5.23 ms. Same runs, `mask_draw/720p_near_face_dental` 4.8114, 4.8631, 4.8971 ms: 4.86 ms | 7.43 8.75 12.14 at the first round's start / 3.39 4.85 8.76 at the last's end. Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: Under load: runs 1 to 3 started at a 1-minute load of 9.68, 5.86 and 5.25 and ended at 3.86, 2026-12-07; measured at `885b180` (#452's head) with D5-render uncommitted, under load; to be re-measured idle | not measured |
| `cover/720p_dental_mask_2_faces` (same bench) | Same, two near faces at x = -11 and 11 cm, regions of 300x360 | 13 ms | 8.90 ms (same rounds; 8.90, 8.83, 8.90, 8.91, 8.82; three-panel 9.42 ms). Round 2, on the earlier mesh: 10.9 ms (median, 2026-12-09, `1e9804c`). Earlier: 11.059, 11.522, 10.842 ms: 11.06 ms. Same runs, `mask_draw/720p_two_near_faces_dental` 10.53 ms | 7.43 8.75 12.14 at the first round's start / 3.39 4.85 8.76 at the last's end. Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same runs | not measured |
| `cover/720p_dental_mask_close_face` (same bench) | Same, one face frontal at 16 cm (244,648 fully covered pixels), region 1100x700 | 30 ms | 23.2 ms (same rounds; 23.18, 24.30, 23.84, 23.12, 23.20; three-panel 20.1 ms). Round 2, on the earlier mesh: 26.4 ms (median, 2026-12-09, `1e9804c`). Earlier: 25.864, 26.013, 25.694 ms: 25.9 ms. Same runs, `mask_draw/720p_close_face_dental` 25.47 ms. Above the 11.1 ms of ADR-0025 l.78's proposed criterion, under load: the design's escalation (D5 s.7) goes to the maintainer once an idle figure exists | 7.43 8.75 12.14 at the first round's start / 3.39 4.85 8.76 at the last's end. Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same runs | not measured |
| `cover/720p_dental_mask_2_close_faces` (same bench) | Same, two faces at 16 cm, 7 cm either side of the axis, regions of 700x700 | none: a recorded exception over the 33.3 ms ceiling (above) | Round 2: 55.6 ms (median, 2026-12-09, `1e9804c`). Earlier: 56.175, 57.540, 56.097 ms: 56.2 ms. Above 11.1 ms, under load, as the row above | Round 2: 2.75 3.42 5.15 / 3.66 3.65 4.98. Earlier: same runs | not measured |
| `preview/offer_1280x720_wanted` (`garim-app`, `cargo bench -p garim-app --bench preview`) | `PreviewTap::offer` of a covered 1280x720 BGRA output frame, reader wanting pictures; runs inside `send_with`, so it adds to the time the transport's slot is lent. `preview/offer_1280x720_not_wanted`: 2.05 ns | not set (provisional) | 0.194 ms on the development Mac (Apple M1, above), under heavy load; provisional | 21.79 20.80 13.68 / 15.30 19.08 14.31, 2026-12-01 | not measured |
| `composite/720p_blur_soft_edge` (`garim-render`, `cargo bench -p garim-render --bench cover -- composite/`) | `FrameCover::cover` under `NoPerson` with 흐림 (ADR-0028) and the soft-edged synthetic matte (`hooks::soft_edge_matte`, 256 x 144) run on the frame: the strong blur drawn at full size, the matte scaled bilinearly, one blend loop into the output. Same run: `_half` 4.85, `_empty` 5.02, `_full` 5.01 ms. The way of blending chosen from three measured, all byte-identical: C1 (this), C2 (spans of weight 0 or 255 copied) 5.72 / 5.75 ms, C3 (no full-size blur; the small plane scaled up inside the blend) 4.89 / 4.72 ms, C1 then 4.89 / 4.83 ms (two runs, 2026-12-11, 1-minute load 6.76 to 3.44); C3's worst case (`_half`) 7.15 / 6.87 ms against C1's 4.94 / 4.85 | proposed 6 ms | 5.07 ms (median, 2026-12-11, base `2720e9b` with the compositor uncommitted) | Load: base `3.69 8.19 7.06 / 3.46 7.64 6.91`, change `3.46 7.64 6.91 / 3.68 6.33 6.49`, base `3.68 6.33 6.49 / 3.09 5.83 6.30` | not measured |
| `composite/720p_blur_soft_edge_square` (same bench, `-- composite/720p_blur_soft_edge`) | `composite/720p_blur_soft_edge` with the multiclass model's 256 x 256 matte (`hooks::soft_edge_matte_square`, the same ellipse scaled to 256 rows; ADR-0028's amendment of 2026-12-14): the row table of that height. Same rounds, `composite/720p_blur_soft_edge` after the change: `time:` 4.795, 4.789, 4.837 ms, median of the third 4.783 ms (its row's 5.07 ms was measured 2026-12-11 under another load) | 6 ms, as the landscape row's | 4.772 ms (median of the third of three rounds, 2026-12-14, 08:10 to 08:12 KST, `ded66f1` with the benches uncommitted); `time:` 4.785, 4.788, 4.811 ms. Provisional: measured at 1-minute loads of 5.7 to 9.9; to be read again on a quiet machine | 6.40 7.17 5.82 / 5.63 6.93 5.78; 5.63 6.93 5.78 / 5.14 6.71 5.73; 5.14 6.71 5.73 / 5.32 6.65 5.73 | not measured |
| `composite/720p_picture_soft_edge` (same bench) | Same with 이미지, a fitted 1920x1080 synthetic picture. Same run: `_half` 1.43, `_empty` 1.43, `_full` 1.48 ms. C2 2.16 / 2.24 ms, C1 then 1.48 / 1.47 ms | proposed 1.7 ms | 1.43 ms (same run) | same | not measured |
| `matte_plane/chain` (bench `matte_plane` of `garim-app`), 256x144 and 256x256 | One matte step's plane work on a synthetic probability plane: `close_then_erode`, `blur_probabilities`, `matte_alpha` in that order, in place, no allocation (matte thread; ADR-0028's amendment of 2026-12-22) | 0.19 ms; 0.33 ms | 0.157 ms; 0.271 ms (criterion [155.63 156.78 158.05] and [267.21 270.64 275.03] µs), 2026-12-22, plane code as merged in `e2f8a795`. Provisional: not a quiet machine | 20 just before, 7.9 just after (one-minute load) | not measured |
| `matte_plane/close_then_erode`, `/blur_probabilities`, `/matte_alpha` (same bench) | The chain's three parts alone, at 256x144; 256x256 | not set | 0.106; 0.176 ms, 0.041; 0.069 ms, 0.013; 0.023 ms (same run) | same run | not measured |
| `composite/720p_tile_weights`, `_square` (`garim-render`, bench `cover`) | `TileWeights::fill` alone on the soft-edged synthetic mattes: one weight per tile of the strong blur's small plane, no allocation (output thread; ADR-0028's amendment of 2026-12-23) | 0.08 ms; 0.11 ms | 0.060; 0.084 ms (criterion `time:` [0.0589 0.0606 0.0630] and [0.0836 0.0839 0.0842] ms; a second reading 0.0592 and 0.0835), 2026-12-23 | same sitting | not measured |
| The blur composite and cover rows after centre-fill (same bench; the rows `composite/720p_blur_soft_edge`, `_square`, `cover/720p_dental_mask_1_face_bg_blur`, `cover/720p_dental_mask_close_face_bg_blur` above keep their earlier figures) | The same rows with the backdrop made by the weighted passes (ADR-0028's amendment of 2026-12-23), read base, change, base, change, base in one sitting on 2026-12-23 (criterion `time:`, load 2.5 to 4.7; a first sitting was void, a base having read over a budget under load) | unchanged: 6, 6, 12.5 (proposed), 33 (proposed) ms | base 4.94, 4.90, 5.03 against 5.44, 5.27; 4.91, 4.92, 4.98 against 5.27, 5.41; 9.44, 9.52, 9.45 against 9.83, 9.85; 29.86, 28.56, 29.68 against 28.98, 29.35 ms | same sitting | The change costs 0.30 to 0.52 ms on the composite rows (6 to 11 %) and 0.36 ms on the one-face row (3.8 %): over the bench skill's 3 % line, under every budget; the close-face row's bases spread 1.3 ms, more than the change |
| `cover/720p_dental_mask_1_face_bg_blur` (same bench, `-- cover/720p_dental_mask`) | `cover/720p_dental_mask_1_face` with 흐림 and the soft-edged matte: the composite into the cover's scratch picture, copied, the mask drawn over it, the frame kept. Same run: `cover/720p_dental_mask_1_face` 5.77 ms (base before / after: 5.35, 5.35 ms) | proposed 12.5 ms | 10.3 ms (same run) | same | not measured |
| `cover/720p_dental_mask_1_face_bg_picture` (same bench) | Same with 이미지 | proposed 8.5 ms | 6.91 ms (same run) | same | not measured |
| `cover/720p_dental_mask_close_face_bg_blur` (same bench) | `cover/720p_dental_mask_close_face` with 흐림 and the soft-edged matte. Same run: `cover/720p_dental_mask_close_face` 27.1 ms (base before / after: 26.5, 26.9 ms). Under the 33.3 ms ceiling by 2.3 ms; a loaded run the same day (1-minute load 7.45 / 6.66) read 32.0 ms | proposed 33 ms: kept under the 33.3 ms ceiling, so about 6 % above the median | 31.0 ms (same run) | same | not measured |
| `output/bgra_to_yuyv_1280x720` (`garim-vcam`, `cargo bench -p garim-vcam --bench yuyv`) | `yuyv::convert` (reached through `garim_vcam::fake::convert`) of one synthetic 1280x720 BGRA frame to YUYV, BT.601 limited range, rounded to nearest as ADR-0017 fixes; the Linux virtual camera's writer runs it once per frame (ADR-0022) | not set | `median.point_estimate` not recorded; criterion's `time:` line read 633 / 640 / 647 µs (its low / middle / high estimates) on the development Mac (Apple M1, above), under load (other work running); about 2% of a 33.3 ms frame period. Measured by the Linux lane | not recorded, 2026-12-02 | not measured |
| `landmarks/crop_256` (`garim-vision`, `cargo bench -p garim-vision --bench landmarks`) | The landmark crop alone (`garim_vision::hooks::landmark_crop`): a crop of 420 x 420 px turned by 0.2 rad, sampled from a gradient BGRA 1280x720 frame into the model's 256 x 256 RGB input (bilinear, border replicated, rounded to 8 bits); once per landmark call, at most two a frame | not set; proposed to the maintainer with the landmark model's budget | Round 2: 0.669 ms (median, 2026-12-09, `1e9804c`). Earlier: 0.699 ms (one run, default options, on the development Mac above: Apple M1, `MacBookAir10,1`, macOS 26.6.2), under load (other jobs running); criterion's `time:` line 694.51 / 700.85 / 708.69 µs. An earlier run the same day, before each sample looked its two rows up once instead of four times: 0.907 ms, at a load of 7.82 6.49 6.07 / 6.85 6.51 6.11, so part of the difference is the load | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: 2.31 4.87 6.04 / 2.93 4.81 5.98, 2026-12-05, base commit `5608142` with the landmark change uncommitted | not measured |
| `landmarks/run` (same bench; needs `GARIM_ONNXRUNTIME_TEST_LIBRARY`) | One whole `Landmarker::landmarks` call on the same frame and crop: the crop, the run of the bundled landmark model (ONNX Runtime on the CPU, one thread) and the decode | 7 ms (provisional: to be read again on a quiet machine) | Round 2: 5.75 ms (median, 2026-12-09, `1e9804c`). Earlier: 6.21 ms (same run); criterion's `time:` line 6.2389 / 6.2954 / 6.3583 ms (the earlier run: 7.06 ms) | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: same run | not measured |
| `landmarks/smooth_478` (same bench; the model is not run, but the bench binary loads it for `landmarks/run`, so it needs `GARIM_ONNXRUNTIME_TEST_LIBRARY` too) | One `LandmarkFollower::follow` of one tracked face 33 ms after its last frame, with a scripted run that copies 478 points (a 200 px grid moving 3 px a frame): the bounds, the next crop and the One Euro smoothing of 478 x 3 coordinates; once per landmark target, at most two a frame | not set | Round 2: 4.24 µs (median, 2026-12-09, `1e9804c`). Earlier: 4.43 µs (one run, default options, on the development Mac above: Apple M1, `MacBookAir10,1`, macOS 26.6.2), under load (other sessions' jobs running); criterion's `time:` line 4.4037 / 4.4280 / 4.4570 µs | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: 2.94 3.12 2.96 / 4.80 3.63 3.16, 2026-12-05, base commit `9446c2f` with the tracking change uncommitted | not measured |
| `pose/face_pose` (`garim-vision`, `cargo bench -p garim-vision --bench pose`) | `face_pose` on MediaPipe's landmarks of the canonical face rendered at a yaw of 20 degrees (fixture `axis_006`, 1280x720): the checks, the Procrustes fit and the three refinement steps; once per face per frame | not set; proposed to the maintainer with the landmark model's budget | Round 2: 7.89 µs (median, 2026-12-09, `1e9804c`). Earlier: 7.98 µs (one run, `--warm-up-time 1 --measurement-time 3`, on the development Mac above: Apple M1, `MacBookAir10,1`, macOS 26.6.2), under load (another job running); criterion's `time:` line 8.08 / 8.12 / 8.16 µs; a second run the same day, same options: 7.90 µs (load 4.08 3.52 3.90 / 3.68 3.45 3.88) | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: 5.37 4.40 4.34 / 5.57 4.55 4.40, 2026-12-05, base commit `c4719bd` with the pose change uncommitted | not measured |
| `gate/five_point_error` (`garim-vision`, `cargo bench -p garim-vision --bench gate`) | `five_point_error` on one plausible face (`hooks::plausible_face`: the synthetic frontal landmarks turned by yaw 25, pitch -10, roll 5 degrees, 50 px between the eyes, 1280x720) and its own detection: two eight-point means, three points, two eye distances, five distances; once per face with landmarks per frame | not set | Round 2: 39.7 ns (median, 2026-12-09, `1e9804c`). Earlier: 40.7 ns (one run, default options, on the development Mac above: Apple M1, `MacBookAir10,1`, macOS 26.6.2), under load (other sessions' jobs running); criterion's `time:` line 40.374 / 40.698 / 41.032 ns (the earlier run, of the box-height form, under a load of about 19: 79.3 ns; the two loads differ too much to read a change of the code from them) | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: 13.39 7.51 6.50 / 10.08 7.19 6.41, 2026-12-06, base commit `3ef36c5` with the gate's measures uncommitted | not measured |
| `gate/yaw_against_ray` (same bench) | `yaw_against_ray` on the pose `face_pose` fits to the same face (fitted once outside the measurement; `pose/face_pose` measures the fit) | not set | Round 2: 13.7 ns (median, 2026-12-09, `1e9804c`). Earlier: 14.2 ns (same run); criterion's `time:` line 14.106 / 14.218 / 14.347 ns (the earlier run: 18.7 ns) | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: same run | not measured |
| `gate/mask_ready` (same bench) | `mask_ready` on the same face and its own detection (ready to start): the detector's score, the pose's eye distance, the two eye distances, the five-point error, one `face_pose` and the yaw against the ray, compared with the gate's bounds; once per face with landmarks per frame. Nearly all of it is the `face_pose` inside (`pose/face_pose`: 7.98 µs on another face) | not set | Round 2: 8.09 µs (median, 2026-12-09, `1e9804c`). Earlier: 8.40 µs (one run, default options, on the development Mac above: Apple M1, `MacBookAir10,1`, macOS 26.6.2), under load (other sessions' jobs running); criterion's `time:` line 8.3996 / 8.4569 / 8.5403 µs. Same run: `gate/five_point_error` 40.7 ns, `gate/yaw_against_ray` 14.2 ns (no change reported against the earlier run) | Round 2: 3.72 3.72 4.84 / 4.30 3.77 4.75. Earlier: 3.75 3.29 3.05 / 3.25 3.22 3.04, 2026-12-06, base commit `fc5e2d3` with the gate uncommitted | not measured |
| `light/skin_slope` (`garim-vision`, `cargo bench -p garim-vision --bench gate -- light/`) | `skin_slope`, the scene light's estimate (ADR-0025's amendment), on the gate rows' plausible face and its pose over a 1280x720 frame whose grey rises from left to right (every sample read, none near black): the 63 samples' posed normals, their 3x3 patches, the 4x4 normal equations and their Cholesky solve; once per face given landmarks per frame | not set | 1.19 µs (median of five rounds, 2026-12-19, base `180fcb2f` with the estimate uncommitted, release, the M1; round estimates 1.18, 1.18, 1.19, 1.25, 2.03 µs; the last round under rising load). Not idle: other sessions ran | 3.54 3.38 4.79 at the first round's start / 6.25 4.43 4.45 at the last's end | not measured |
| `gate/mask_inside_two_faces` (`garim-render`, `cargo bench -p garim-render --bench cover -- gate/`) | `MaskShape::covers`, the mask's trust test (ADR-0025 section 4), on two faces at 1280x720, both passing: the dental shape (`MaskShape::dental()`, 475 vertices, 864 triangles, its head proxy) at 60 cm, 15 cm either side of the axis, unturned, asked at MediaPipe's canonical nose tip and mouth corners; each call poses the mesh into its stack buffers and asks three points. Once per face put to the mask-ready gate. To be measured again idle (ADR-0025 section 8) | not set | 31.1 µs (median of five quiet rounds, 2026-12-13, base `5d71a12` with the resampled mesh uncommitted, release, the M1, no other build or test runner seen before or after any round; round estimates 31.13, 31.13, 31.35, 31.19, 31.12). Round 2, on the earlier mesh (2,415 vertices, 4,624 triangles): 146 µs (median, 2026-12-09, `1e9804c`). Earlier: 156 µs for the two (one run, default options, on the development Mac above), under load; criterion's `time:` line 154.24 / 155.77 / 157.31 µs. The earlier figure, 95.0 µs, was on a synthetic bent grid of the same counts, also under load | 7.43 8.75 12.14 at the first round's start / 3.39 4.85 8.76 at the last's end. Round 2: 5.25 4.05 4.81 / 4.90 4.03 4.79. Earlier: Not idle: other sessions and another worker's build kept the 1-minute load near 6 to 7 (6.09 7.13 7.36 at the start, 5.84 7.24 7.43 at the end), 2026-12-07, the merge of `origin/main` (`c87140d`) into #452's branch, uncommitted; to be re-measured idle | not measured |

The capture rows come from three runs of the same code on 2026-11-30, each
read from `median.point_estimate`, with the load before / after:

- Run A: `cargo bench -p garim-capture --bench publish`; 9.02 13.81 11.70 /
  11.09 13.48 11.70.
- Run B: `cargo bench -p garim-capture --bench publish -- --warm-up-time 2
  --measurement-time 4`; 1-minute load 11.06 / 15.79.
- Run C: the same command as run B; 1-minute load 15.79 / 12.73.

Under load, individual rows varied by up to three times between runs of
the same code, while others, such as uncropped NV12, did not move; the
cause of which row moves is not known. No row of this table should be read
as better than about a factor of three until the quiet-machine measurement
is made.

`compose/720p_fake_cover` measures the neutral pre-fill plus the fake
cover, which writes every byte one at a time; it is the frame of reference
for `compose`'s own cost, not an estimate of a real cover's.

The `cover/720p_mask_*` and `cover/720p_emoji_*` rows (track A3.2) were
measured on 2026-12-01 on base commit `6fabeee` (runs B and C) and
`7985ad0` (run A), with A3.2's uncommitted changes. "Plain fill" is the
same bench before A3.2, when both styles drew the fill only (load 9.97
6.77 7.82 / 6.38 6.39 7.61). Run A: the first drawing loop, which visited
the turned square's whole bounding box and recomputed the inverse mapping
per pixel (load 45.89 37.00 23.81 / 6.31 19.78 19.41). Run B: the same
loop, again, with the full-frame single face added (load 16.28 13.14
15.76 / 27.27 28.43 24.07). Run C: the current loop, which clips each row
to the span where the square can be, steps the picture coordinates by a
constant increment along the row and copies opaque samples without
blending (load 24.02 27.55 23.88 / 12.24 22.86 22.49). The machine was
heavily loaded throughout (other agents' builds and containers), and
loads differed between runs: run A's 64-region figure against run C's
(both near the lighter end of the load range) is the fairer comparison,
about a third less. These rows carry the factor-of-three caveat above.
The cost is the sum of the drawn squares' areas, about 10 ns a pixel
under this load for the bilinear sample and blend. The 64-region worst
case is about 18 frame periods: it is recorded against
<https://github.com/ndotcom/garim/issues/51> (a late frame becomes a
neutral frame, never a bare face) and has no budget.

The bench fixture's eye vector (`tilted()` in
`crates/garim-render/benches/cover.rs`) grows with the region: (100, 36)
up to a region 300 wide, a third of the width at the same slope above it,
so (366, 131) in the `*_1_face_full_frame` rows and (426, 153) in the
`*_64_full_frame` rows. Eye points closer than an eighth of the region's
width are not used for the roll (`placement.rs`, `usable_eyes`); a fixed
106 px vector is under an eighth of a full-frame region's width, and those
rows would draw upright and stop measuring the turned artwork.

`cover/*_mosaic_64_full_frame` are the mosaic's worst case
(<https://github.com/ndotcom/garim/issues/51>): the cost is the sum of the
mosaicked regions' areas, so 64 full-frame regions cost about 64 frames'
worth. The red team measured 28.9 ms and 67.6 ms for these in a release
build: the 1080p case is about twice the 33.3 ms frame period, and the
720p case nearly fills it.

Earlier figures from the same machine under load (`docs/roadmap.md`,
section 9, read from criterion's `time:` line): NV12 0.25 ms and UYVY/YUY2
0.33 to 0.62 ms at `c81ee28`; pre-processing 0.85 ms (720p) and 1.8 ms
(1080p), decoding with NMS 0.08 to 0.23 ms, tracking 0.05 ms and
`detect_720p` 17.3 ms at `49f83bf`.

## How to run

| Rows | Command |
| --- | --- |
| `capture/*` | `cargo bench -p garim-capture --bench publish` |
| `preprocess/*`, `decode_nms/*`, `track_update/*`, `detect_720p` | `GARIM_ONNXRUNTIME_TEST_LIBRARY=<path to libonnxruntime> ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1 cargo bench -p garim-vision --bench vision` (`python3 scripts/fetch_onnxruntime.py` fetches the library) |
| `landmarks/*` | `GARIM_ONNXRUNTIME_TEST_LIBRARY=<path to libonnxruntime> ORT_DISABLE_TELEMETRY=1 ORT_RUNNING_UNIT_TESTS=1 cargo bench -p garim-vision --bench landmarks` |
| `pose/face_pose` | `cargo bench -p garim-vision --bench pose` (no ONNX Runtime needed) |
| `gate/*`, `light/skin_slope` | `cargo bench -p garim-vision --bench gate` (no ONNX Runtime needed) |
| `gate/mask_inside_two_faces` | `cargo bench -p garim-render --bench cover -- gate/` (garim-render's `gate` group) |
| `policy_update/*`, `compose/*` | `cargo bench -p garim-core --bench policy` |
| `cover/*` | `cargo bench -p garim-render --bench cover` |
| `mask_draw/*` | `cargo bench -p garim-render --features test-hooks --bench cover -- mask_draw` |
| `output/*` | `cargo bench -p garim-vcam --bench yuyv` |

Then read every median, in nanoseconds:

```sh
for f in $(find target/criterion -path '*/new/estimates.json'); do
  printf '%s %s\n' "$f" "$(jq '.median.point_estimate' "$f")"
done
```

Criterion stores `track_update/max_faces` under
`target/criterion/track_update_max_faces/`. Record the machine, the load
averages before and after, the date and the commit with every new figure.

## A camera mode scaled by the system (macOS; measured by hand, not a bench row)

ADR-0017's amendment of 2026-12-07 lets the macOS backend ask the system to
scale a camera mode that does not crop to the output. No criterion bench can
measure it (it needs a camera), so this is a measurement with real cameras,
kept here because the amendment asked for a number: the backend's example
tool opening a camera for 301 frames, three interleaved runs per case, process
CPU by `/usr/bin/time -l` (it includes listing, opening and closing the
device), on the development Mac on 2026-12-07 with no other build running.

| Case | Device mode | Process CPU per frame (median) | Median interval |
| --- | --- | --- | --- |
| built-in camera, 1280x720 (as before) | 1280x720 | 7.11 ms | 33.33 ms |
| USB camera, 1280x720 (as before) | 1280x720 | 8.80 ms | 33.01 ms |
| built-in, output 960x540, scaled by the system | 1280x720 | 7.51 ms | 33.35 ms |
| USB, output 960x540, cropped as before | 960x720 | 8.34 ms | 32.98 ms |
| USB, output 1024x768, scaled from 1920x1080 with another aspect | 1920x1080 | 9.77 ms | 33.06 ms |
| built-in, output 1280x960, enlarged | 1280x720 | 8.17 ms | 33.33 ms |

Every run delivered its frames at the camera's rate with no refused buffer.
The differences lie inside the run-to-run spread (the built-in 1280x720 runs
alone span 4.09 to 7.48 ms): the scaled path keeps the rate and costs at
most a few percent of a frame interval; three runs cannot rank the paths
more finely. The camera daemons' own CPU did not change with scaling. No
budget is set. Not measured: Motion-JPEG modes, 4K modes, the GPU's share,
macOS 14 and 15, the Windows route.
