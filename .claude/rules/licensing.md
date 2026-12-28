---
paths:
  - "models/**"
  - "assets/**"
  - "deny.toml"
  - "about.toml"
  - "THIRD_PARTY.md"
  - "**/Cargo.toml"
  - "**/LICENSE*"
  - "**/NOTICE*"
---

# Licensing rules

Garim is GPL-3.0-or-later (see `docs/adr/0001-license-gpl3.md`). That choice
lets us reuse GPL-2.0-or-later and GPL-3.0 code (OBS virtual camera,
obs-backgroundremoval) but it does **not** make non-free weights usable.

## Code dependencies
- Allowed via `deny.toml`: permissive (MIT, Apache-2.0, BSD, ISC, Zlib,
  MPL-2.0, Unicode, CC0, 0BSD, BSL-1.0, Unlicense), LGPL, GPL-2.0-**or-later**,
  GPL-3.0-only/or-later. Not allowed: GPL-2.0-**only** (incompatible with
  GPLv3), AGPL (would add network terms), SSPL, BUSL, non-commercial, no
  license. If `cargo deny check licenses` fails, stop and ask; never add an
  `exceptions` entry on your own.
- Copied source (OBS, softcam, cameraextension, crystal-mask algorithm port)
  keeps its copyright/license header and gets a row in `THIRD_PARTY.md`:
  origin URL, commit, license, what was taken.

## Model weights (`models/`)
- Bundled: YuNet (MIT model / Apache-2.0 zoo; ADR-0006), the Face
  Landmarker (ADR-0024), the Selfie Segmenter's landscape file and the
  multiclass selfie segmenter (Garim's own conversions, ADR-0028 and its
  amendment of 2026-12-14). Planned for phase 4, added under the rule below: MediaPipe
  assets (BlazePose; Apache-2.0, with NOTICE where upstream has one);
  MediaPipe's canonical face model is
  not a model under `models/`: what the product needs of it is Rust
  constants (`canonical.rs`), and its file is committed unmodified beside
  the health mask's generated outputs under `assets/covers/health-mask/`
  (ADR-0025). Each of those models lives in `models/<name>/` with `LICENSE`,
  `NOTICE` (if upstream has one), `MODEL_CARD.md` and a SHA-256 in
  `models/MANIFEST.toml`. GPL-3.0 weights are fine because the app itself is
  GPL-3.0-or-later. Whatever their own licence, weights are not bundled
  when the agreement of the data they were trained on itself limits what
  models trained on it may be used for, as it does for Robust Video
  Matting's released weights (below). That is not YuNet's case: YuNet was
  trained on WIDER FACE (CC BY-NC-ND), whose licence speaks of the images;
  what follows from it for a model trained on them is a risk recorded in
  ADR-0006 and in YuNet's `MODEL_CARD.md`. A "MediaPipe-only" build
  without YuNet is not planned; one would need an ADR of its own.
- Canonical data from an Apache-2.0 MediaPipe asset that the product
  needs as constants is kept in Rust source with the upstream header and
  a change line, as `crates/garim-vision/src/pose/canonical.rs`
  (ADR-0025); `models/<name>/` is for weights loaded at run time; an
  upstream file that only a generator reads is committed unmodified
  beside the generator's outputs, with the licence text, not under
  `models/`.
- Never bundle: InsightFace/SCRFD weights (non-commercial), Ultralytics YOLO
  (AGPL-3.0; GPLv3 §13 would attach AGPL terms, prefer pure-GPL weights such
  as deepcam-cn/yolov5-face), CrowdHuman-trained heads (non-commercial),
  RMBG-2.0 (CC BY-NC), MatAnyone (S-Lab non-commercial), Robust Video
  Matting's released weights (the repository is GPL-3.0, but the weights
  were trained on a dataset whose agreement limits models trained on it
  to non-commercial use; ADR-0028, amendment of 2026-12-14), the Google Meet
  segmentation models under Google's Terms of Service (any file taken
  from Meet's web bundle, such as `segm_full_v679`, `segm_lite_v681` and
  `segm_lite_v509`; no redistribution licence; ADR-0028), DECA/FLAME
  (non-commercial),
  anything with no license file.
- A session may download weights and add them under `models/` when all of
  these hold: an accepted ADR names the model; its licence is one this file
  allows (the "never bundle" list above has no exceptions); the file comes
  from the upstream source written in `MANIFEST.toml`, or was converted by
  Garim from that source with the conversion recorded in its
  `MODEL_CARD.md` (the source's URL, size and SHA-256; the exact command
  and tool versions; the committed file's SHA-256; ADR-0024, maintainer,
  2026-12-05); the same change adds
  `LICENSE`, `NOTICE` (if any), `MODEL_CARD.md` and the `MANIFEST.toml`
  entry with the SHA-256. Run
  `.claude/skills/license-check/scripts/check-model-licenses.sh`, and have
  `license-auditor` review the change before it is reported as done. Any
  other model: stop and ask.

## Pictures in documents (`docs/images/`)
- A picture shown in the README or a document, and never packaged, may be
  made from a stock photograph under a licence that is not GPL-compatible
  when that licence, read at its source and quoted in
  `docs/images/SOURCES.md`, allows modified copies to be redistributed.
  `SOURCES.md` gives the photograph's page, its author as the page names
  them, the licence's name and address, the day it was fetched, the
  original file's size and SHA-256, the crop taken, how the picture was
  made (Garim's version, the style, the command), and says that these
  pictures are not under GPL-3.0-or-later and that the person shown is
  from a stock photograph, not a user of Garim. The original photograph
  is not committed, only pictures of Garim's window made from it; nothing
  under `docs/images/` is copied into `assets/` or a package; the
  README's licence line says that `docs/images/` has its own terms. A
  licence covers the photographer's rights and not the rights of the
  person shown; the maintainer decided to use such photographs knowing
  that (2026-12-28). (Entered by the coordinator on 2026-12-28 on the
  maintainer's word of that day, `engineering.md`, "Development with a
  real camera"; the licence auditor's conditions of that day; wording to
  be reviewed by the maintainer.)

## Generated images (`assets/`)
- An image made with a generation tool may be bundled when that tool's
  terms, read at their source and quoted where the asset's `SOURCES.md`
  cites them, put no condition on distributing the output that conflicts
  with GPL-3.0-or-later, and the origin is disclosed: `SOURCES.md` says
  which tool made it, when, what a person changed afterwards, and that it
  is licensed "to the extent that the file is subject to copyright". It
  is never described as a drawing made by hand or as having no
  third-party origin. `license-auditor` reviews the terms and the
  wording before the file is committed, and the person who made the
  image, or, for an image an agent generated at a person's request, that
  person, states its origin themselves in the pull request, saying that
  an agent made it and what they did not see themselves (maintainer,
  2026-12-08: "응"; the first such asset is the application icon; the
  clause on an agent's image: maintainer, 2026-12-20: "응", ADR-0031).

## Distribution artifacts
- The Microsoft C++ runtime and toolchain libraries a Windows build links
  (the C runtime, `delayimp.lib`) are system libraries under GPL-3.0
  section 1; they need no row in `THIRD_PARTY.md` (maintainer,
  2026-12-01).
- Every release archive, and every installer or bundle made from it,
  includes `LICENSE`, `THIRD_PARTY.md`, the generated
  `THIRD_PARTY_LICENSES.html` (cargo-about), each model's LICENSE/NOTICE,
  and the licence and notice files of every bundled asset under `assets/`,
  at their repository paths (`scripts/package_asset_licences.sh`;
  maintainer, 2026-12-01). A binary is never shipped without them.
- Source for the exact release tag must be available (GPL §6): tags are
  pushed before binaries are published.
