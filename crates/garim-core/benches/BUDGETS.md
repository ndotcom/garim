# Hot-path benchmark budgets

`engineering.md` asks for a budget for every hot-path benchmark. This file
does not meet that rule yet. Only two budgets have a source and are set
below; every other row reads "not set". What is missing is a split of the
frame period per stage. That split is for the maintainer to decide, and it
needs a measurement on the target class of machine (a 2018-class laptop
CPU), which nobody has made. Rows are not given invented numbers in the
meantime. One open finding is recorded against the 720p30 target:
`detect_720p` took 17.3 ms in track A2's run (criterion's `time:` figure)
and had a median of 17.4 ms in the run below, both under load on an Apple
M1. That is more than half of one
33.3 ms frame period, for one stage alone.

## Budgets that are set

| Budget | Applies to | Source |
| --- | --- | --- |
| 33.3 ms | Any stage that runs on one thread once per frame: a ceiling, not a share | The 720p30 target in `CLAUDE.md` (one frame period at 30 fps) |
| 11.1 ms | `capture/publish_nv12_1280x720` | `docs/roadmap.md`, section 9, the entry for A6 task 1 ("far under the 11.1 ms budget"). The criterion, a median under a third of a 30 fps frame period on the development Mac, was set in track A6's plan |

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
- Criterion's defaults (100 samples, 3 s warm-up, 5 s measurement).
- The "M1 median" column is criterion's median of the per-iteration times
  of the samples, `median.point_estimate` in
  `target/criterion/<group>/<bench>/new/estimates.json`, in nanoseconds
  there. It is not the middle figure of criterion's `time:` line, which is
  the slope estimate (or the mean when criterion fits no slope).
- 2018-class laptop: not measured.

## Rows

| Bench id | Input | Budget | M1 median | Load before / after | 2018 laptop |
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
| `detect_720p` | One whole YuNet detect on a gradient 1280x720 frame, ONNX Runtime on the CPU | not set | 17.4 ms | same run | not measured |
| `policy_update/faces_1` | `CoverPolicy::update`, 1 face detected again, equal stamps | not set | 0.172 µs | 9.16 12.58 11.50 / 8.99 12.03 11.37 | not measured |
| `policy_update/faces_8` | Same, 8 faces | not set | 0.331 µs | same run | not measured |
| `policy_update/faces_32` | Same, 32 faces | not set | 1.36 µs | same run | not measured |
| `policy_update/full_table` | 64 records full, a newcomer refused every frame | not set | 4.38 µs | same run | not measured |
| `compose/720p_fake_cover` | `compose` with a `Covered` plan made by the policy and `FakeCover::marker`, 1280x720 BGRA | not set | 4.63 ms | same run | not measured |
| `cover/720p_whole_face_1_face` | `FrameCover::cover` through `run_cover`, pattern 1280x720, `Covered`, one 300x360 fill | not set | 0.286 ms | 9.12 4.98 4.47 / 5.76 4.80 4.44 | not measured |
| `cover/720p_whole_face_8_faces` | Same, eight 150x180 fills | not set | 0.288 ms | same run | not measured |
| `cover/720p_mosaic_1_face` | Same, one 300x360 mosaic at 보통 | not set | 0.379 ms | same run | not measured |
| `cover/720p_mosaic_8_faces` | Same, eight 150x180 mosaics | not set | 0.510 ms | same run | not measured |
| `cover/720p_mosaic_64_overlapping` | Same, 64 overlapping 600x600 mosaics | not set | 12.5 ms | same run | not measured |
| `cover/720p_strong_blur` | `FaceNotFound(StrongBlur)` | not set | 3.55 ms | same run | not measured |
| `cover/720p_pass_through` | `NoPerson`, the camera picture copied | not set | 0.270 ms | same run | not measured |
| `cover/720p_mosaic_64_full_frame` | Worst case: `Holding`, 잘게, 64 regions of the whole frame less a 1 px border (none touches a corner) | not set | 29.0 ms | 2.93 3.87 4.38 / 3.84 4.01 4.42 | not measured |
| `cover/1080p_mosaic_64_full_frame` | Same at 1920x1080 | not set | 64.6 ms | same run | not measured |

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
| `policy_update/*`, `compose/*` | `cargo bench -p garim-core --bench policy` |
| `cover/*` | `cargo bench -p garim-render --bench cover` |

Then read every median, in nanoseconds:

```sh
for f in $(find target/criterion -path '*/new/estimates.json'); do
  printf '%s %s\n' "$f" "$(jq '.median.point_estimate' "$f")"
done
```

Criterion stores `track_update/max_faces` under
`target/criterion/track_update_max_faces/`. Record the machine, the load
averages before and after, the date and the commit with every new figure.
