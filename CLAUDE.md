# Garim (가림) — project instructions for Claude Code

Garim is a free, GPL-3.0-or-later face-covering webcam filter for Windows, macOS and
Linux. It detects the user's face, covers it (3D-shaded solid mask or blur),
optionally replaces the background, and publishes the result as a virtual
camera that Zoom/Meet/Teams/browsers can select. It sits in the tray, wakes
only while some app reads the virtual camera or the user has its window
open (the preview), and sleeps afterwards.

> 대화는 한국어로 해도 됩니다. 코드, 주석, 커밋 메시지, 문서(ADR 포함)는 영어로 씁니다.

## Non-negotiable invariants (privacy by design)

1. **The cover does not come off by accident** (ADR-0004). While covering is on and a face
   is found it is covered; under the health-mask style that means its mask
   (nose and mouth, and the chin down to the mask's lower edge, which may
   leave the chin's lower end uncovered; the eyes are left uncovered,
   though the mask's upper edge can cover the inner corners of the eyes,
   more often at a raised chin; under the second mask shape up to 35 pixels
   inside the mask's outline can be bare at a face that fills far more
   than the frame (the head 10 cm from the camera), and on small faces the lower lip's lower points can lie
   below the mask's edge: `privacy-invariants.md`), or a blur over its
   region, or the picture standing on a
   frame in which it was masked or blurred (a face that did not count
   then, below, may be bare in that frame); from the frame after the
   mask hold's first mask until the hold is dropped no blur is drawn
   and a face whose mask is not drawn shows, on purpose, said only by
   the window's strip (ADR-0004's amendment of 2026-12-21); a mask kept on
   a turned face
   can leave the nose uncovered; such a frame may stand for up to 11
   seconds (1 second beside other masked faces) or be held for up to 60
   seconds under "the last covered frame held still"; this is not on
   purpose (a limit the maintainer accepted on 2026-12-07; ADR-0025).
   Under the emoji style a found face is covered by its emoji or by the
   picture the user chose in its place (or blurred when that cannot be
   drawn or no picture is held), and what the emoji or picture does not
   reach, lags behind or leaves transparent stays visible.
   Under every style above, a found face is one that counts: a detected
   face whose record is confirmed (at least 0.3 seconds and three
   detections, or confirmation inherited from a remembered place or,
   for a new record, from the region of a held confirmed face), or
   one whose record was made while the exemption was open: from a
   start, or from a capture silence, up to and including the frame in
   which a confirmed face is next detected; a record keeps this from its
   making for as long as it lives, and a capture silence does not give
   it to a record made before it. A face has a record only from its
   first detection scoring 0.45 or more; a detection under 0.45 that
   continues no face with a record has none and does not count, inside
   the exemption too, for as long as its detections stay under 0.45
   (ADR-0004's amendment of 2026-12-27). A detected
   face that does not count is treated as not in the picture: beside a
   covered face it is sent bare until it counts, and no status says so;
   alone, the face-lost setting below decides the frame. A late output
   loop may send such a frame again for at most one second by its
   capture, and under the health-mask style it may stand as the standing
   picture for its bound (11 seconds); it is never kept for "the last
   covered frame held still" (ADR-0004's second amendment of
   2026-12-20), nor is a frame drawn within 0.5 seconds of capture time
   after a frame in which a detection under 0.45 continued no face with
   a record.
   A brief loss (head turn, hand, partial exit) of a face that counts
   holds and enlarges the cover for a grace period (under the
   health-mask style after the hold's first mask, the picture stands
   or the region is left as the frame). When a person is present but
   the face stays lost, the output follows the user's setting: strong blur
   (default), a whole-frame cover (a solid black frame), the last
   covered frame held still (for at most 60 seconds, then the solid
   cover), or show as is. With a background effect on (ADR-0028) the
   camera picture is composited over a blurred background or a picture
   before the covers are drawn; while the background cannot be separated
   the whole frame is blurred or the picture alone is sent, and a fault of
   the background model alone does the same, never the raw frame. Nobody
   in the picture: the scene passes through. Start-up, device changes
   and errors send a neutral frame; an error never falls through to the raw frame. Covering is off only
   while the user has chosen 비활성 under 가리는 방식: then no face is
   covered, the window and the tray say so for as long as it lasts, and
   start-up, device changes and errors still send the neutral frame.
   Garim covers faces
   for appearance; it is not an anonymity tool and is never described as
   one.
2. **No face recognition, ever.** We detect *where* a face is; we never
   compute, store, compare or transmit identity embeddings or biometric
   templates. Do not add such features, dependencies or "nice to have" APIs.
3. **No network except the update check.** Frames, crops, landmarks,
   and logs never leave the machine. Only the updater module may open IP
   connections (local IPC is allowed in the forms ADR-0010 names). On
   macOS Garim asks by itself about once a day whether a newer version
   exists, unless the user turns that off in Settings; so does an
   installed release build on Windows; on Linux only when the user
   presses the button (ADR-0029). On macOS a
   press of 지금 설치 fetches the one update file that a verified
   release file names and then installs it: Garim itself replaces
   `/Applications/Garim.app` with the verified new version, with no
   helper and no password prompt. A further press is needed only
   when the first could not go on. With automatic update on (the
   default; a switch in Settings) Garim on macOS also fetches a newer
   version by itself after a check has found one, and begins to install
   it by itself after five minutes in which nobody uses Garim: no app
   reads Garim Camera and its window is not shown. On Windows a press
   fetches the Setup file a verified release file names and starts it,
   and with automatic update on Garim fetches it by itself and, when
   its window is next opened, says so for 8 seconds and then starts
   Setup; Windows' own prompt follows. With the switch off
   nothing is fetched or installed without a press. Release metadata is signature-verified
   (minisign) before use. Telemetry does not exist.
   One more connection, outside the app: the Windows setup program may
   fetch Microsoft's C++ runtime from Microsoft when it is missing and
   the user presses the button for it (ADR-0010's amendment of
   2026-12-08).
4. **Nothing persists camera images.** No frame, crop or landmark is written to disk
   outside explicit, user-triggered debug exports; the one picture Garim
   writes is the cover the user chose (`own-cover.png` in the
   configuration directory), made by Garim from the file they picked
   (ADR-0030). Never log pixel data.
5. **License hygiene.** Every bundled model has a license we may redistribute
   under GPL-3.0-or-later: Apache-2.0 MediaPipe assets (the Face Landmarker,
   the Selfie Segmenter's landscape file and the multiclass selfie
   segmenter; with NOTICE where upstream has one) and MIT YuNet. Non-commercial or unlicensed
   weights (InsightFace/SCRFD, CrowdHuman-trained heads, RMBG-2.0,
   MatAnyone, Robust Video Matting's released weights (trained on a
   dataset whose agreement limits such models to non-commercial use),
   the Google Meet segmentation models under Google's Terms of
   Service (any file taken from Meet's web bundle, such as
   `segm_full_v679`, `segm_lite_v681` and `segm_lite_v509`)) and
   Ultralytics AGPL models are never bundled. Code copied from
   OBS/obs-backgroundremoval/etc. keeps its copyright header and is listed
   in `THIRD_PARTY.md`.

Rules 1–4 are reviewed by the `privacy-reviewer` subagent; rule 5 by
`license-auditor` and `/license-check`. See `.claude/rules/` for details.

How to work (order of work, design, testing strategy, performance method,
self-review checklist) is in `.claude/rules/engineering.md`; run `/check`
before saying a change is done.

Every development task follows `.claude/rules/workflow.md`, always in this
order: plan, red team, design, red team, implement, red team.

Who does the work is in `.claude/rules/orchestration.md`: the main session
orchestrates on Fable and does not write product code; workers on Opus
(the `implementer` agent) do, and a worker never signs off its own change.
All rules here and under `.claude/rules/` are binding as written.

## Repository layout (planned; adjust as crates land)

- `crates/garim-core`   frame pipeline, state machine, cover policy
- `crates/garim-vision` detection (YuNet), landmarks (MediaPipe Face
  Landmarker), tracking (ByteTrack-style lost-track buffer), segmentation
- `crates/garim-render` mask mesh (canonical face model UVs), shading, blur
- `crates/garim-capture` camera capture behind a trait, pixel-format
  conversion (ADR-0008)
- `crates/garim-vcam`   host side of the virtual camera: IPC + wake/sleep
- `crates/garim-app`    tray/egui UI, settings, updater (only networked crate)
- `platform/macos/`     Swift CMIO Camera Extension (system extension)
- `platform/windows/`   C++ DirectShow source filter (x86, x64 and Arm64X
  DLLs; ADR-0009)
- `platform/linux/`     v4l2loopback / PipeWire helpers (Rust)
- `assets/fonts/`       bundled UI typeface (Pretendard JP, OFL-1.1; ship the
  files unmodified with `OFL.txt`, see ADR-0005)
- `assets/backgrounds/` default background images (24 generated pictures,
  1280×720 JPEG, with `SOURCES.md`; ADR-0031)
- `assets/covers/`      mask drawings (own) and six Noto Emoji files
  (Apache-2.0, unmodified, with their licence; ADR-0015); the health
  mask's maps, generated by Garim's program over MediaPipe's canonical
  face (derived; Apache-2.0 notice kept), beside that canonical face
  file, committed unmodified as the generator's input (ADR-0025)
- `assets/icons/`      the window's icons: Lucide's SVG files (ISC, with
  an MIT part; unmodified, with Lucide's licence file and `SOURCES.md`;
  ADR-0005's amendment of 2026-12-14)
- `assets/not-running/` the picture the camera drivers show while Garim is
  not running: the app icon and Lucide's camera-off glyph on the neutral
  grey, no words, one file for every language, with its inputs, the
  script that composed it and `SOURCES.md` (ADR-0012 rule 1's amendment of
  2026-12-27)
- `assets/icon/`       app icon (the maintainer's, made with OpenAI image
  generation and retouched; GPL-3.0-or-later; `SOURCES.md`)
- `assets/tray/`       tray glyphs (own drawings, SVG source plus 16, 20,
  24, 32 and 44 px PNG)
- `design/`             design tokens and reference CSS (`docs/design/`)
- `models/`             bundled weights, each in `models/<name>/` with
  `LICENSE`, `NOTICE` (if any) and `MODEL_CARD.md`; `models/MANIFEST.toml`
- `docs/adr/`           Architecture Decision Records (MADR); use `/adr`
- `reports/`, `research_notes/`  the research that drove these decisions;
  read `reports/*.md` before changing architecture or model choices

## Build, test, lint (placeholders until the workspace exists)

```sh
cargo build --workspace                       # debug build
cargo lint                                    # alias: clippy, all targets, -D warnings
cargo fmt --all                               # rustfmt (hook also formats on edit)
cargo nextest run --workspace --all-features  # tests (fallback: cargo test)
cargo nextest run -p garim-core -E 'test(mask)' # one crate / filter
cargo deny check                              # licenses, advisories, bans
cargo about generate about.hbs -o THIRD_PARTY_LICENSES.html  # license bundle
cargo bench -p garim-vision                   # criterion; use /bench
```

Platform drivers are built separately and only on their OS:
`platform/macos` with `xcodebuild` (needs Developer ID; see rules),
`platform/windows` with CMake + MSVC. Do not try to build them on Linux.

## Working conventions

- Edition 2024, stable toolchain (`rust-toolchain.toml`). No nightly features.
- `cargo lint` must pass with zero warnings; prefer `#[expect(lint, reason)]`
  over `#[allow]`. No `unwrap()`/`expect()` outside tests; errors are
  `thiserror` enums in libraries, `anyhow` at binary boundaries.
- Hot path (`garim-core`, `garim-vision`, `garim-render`, and
  `garim-capture` from its trait onward) is allocation-free per
  frame: reuse buffers, no `clone()` of frames, measure with criterion
  before and after. Two exceptions: the Motion-JPEG decoder's own
  allocation inside the Linux backend (ADR-0016), and the allocations
  `ort` and ONNX Runtime make inside a run (ADR-0007), an execution
  provider's own threads and buffers included; Garim's own code
  around the run stays allocation-free. Target: 720p30; on macOS the
  reference machine is an Apple M1 (maintainer, 2026-12-04), on Windows
  and Linux a 2018-class laptop CPU.
- Inference: `ort` with `load-dynamic` and EP fallback to CPU; there is no
  second runtime (ADR-0007). Never hard-require a GPU. The background
  effect's multiclass model is run only through the CoreML execution
  provider (macOS); where that cannot run it, the landscape model runs on
  the CPU as before (ADR-0028's amendment of 2026-12-14).
- `unsafe` only in FFI/driver glue, with a `// SAFETY:` comment (fifteen
  exceptions, in `main`, in a test-only counting allocator, in
  `garim-app`'s `harden` module (with two calls that narrow where
  Windows looks for libraries), and in its `platform` module one
  registry read, one call that opens an address, one message box,
  one call that raises a loop thread's scheduling class, one query
  of whether the session is locked, one handler for the system's
  "opened again" notice, one call that joins the starting terminal's
  console, one named event by which a second start asks the first
  to show its window, one read of where Windows keeps Program Files and
  one named event by which the installer Garim started tells it to
  close, see `rust.md`).
- Every `.rs` file starts with `// SPDX-License-Identifier: GPL-3.0-or-later`.
- Tests: unit tests next to code; integration tests in `crates/*/tests/`;
  golden-image tests under `crates/garim-render/tests/snapshots/`.
- Commits: Conventional Commits (`feat(vision): ...`, `fix(vcam-win): ...`).
  Do not commit or push unless asked; never `--no-verify`, never force-push.
- Architectural changes (new crate, new model, new IPC, new dependency with a
  non-trivial license) need an ADR first: run `/adr`.
- Prefer small diffs; do not refactor unrelated code; no drive-by renames.
- Write comments for a reader at HEAD who has not seen this conversation.

## When you are unsure

When a point is ambiguous or hard to judge, research how other projects
handled it before deciding, every time, and cite what you found where the
decision is recorded (`.claude/rules/engineering.md`, "Precedent before
judgement"). Do not decide a hard call from memory.

Ask before: adding a dependency that no accepted ADR names, touching
`LICENSE` or `deny.toml`,
changing driver IPC formats, or adding a model that no accepted ADR names
(models an ADR does name are added under `.claude/rules/licensing.md`).
