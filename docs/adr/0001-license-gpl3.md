---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [research report "가림 캠 필터 공개코드 조사", §4, §8]
informed: [contributors]
---

# License Garim under GPL-3.0-or-later

## Context and Problem Statement

Garim is a free desktop app assembled largely from existing open-source
pieces. The virtual-camera layer has no Rust crates and the best reference
implementations (OBS Studio's macOS CMIO camera extension and Windows
DirectShow filter, GPL-2.0-or-later; obs-backgroundremoval, GPL-3.0) are
copyleft. The strongest temporal-matting model, RVM, is GPL-3.0 (code and
weights). An earlier plan assumed an MIT/freeware binary, which would have
forced us to re-implement all of that from scratch.

## Decision Drivers

- Ability to **copy** rather than merely study the OBS virtual camera code
  and GPL background-removal projects.
- No commercial licensing plans; the project is free software funded by
  donations.
- Compatibility with the permissive crates (MIT/Apache-2.0/BSD) that make up
  the Rust stack, and with Apache-2.0 ML assets (MediaPipe).
- Ability to bundle GPL-3.0 weights (RVM) as the high-quality matting path.
  (Note, 2026-12-14: this does not hold for RVM's released weights, whose
  training data's agreement limits models trained on it to non-commercial
  use; ADR-0028, amendment of 2026-12-14. GPL-3.0 weights without such a
  limit can still be bundled.)

## Considered Options

1. MIT (or MIT OR Apache-2.0) — the Rust default.
2. GPL-3.0-or-later for the whole application.
3. Split: permissive Rust core, GPL drivers as separate "mere aggregation"
   processes.

## Decision Outcome

Chosen option: "GPL-3.0-or-later", because it unlocks direct reuse of the
GPL-2.0-or-later OBS virtual-camera code and GPL-3.0 segmentation projects,
costs nothing for a non-commercial free app, and remains compatible with
every permissive dependency and Apache-2.0 model asset we plan to bundle.

### Consequences

- Good, because the virtual-camera layer (the costliest part) can start from
  OBS/softcam/cameraextension code with attribution instead of a rewrite.
- Good, because RVM (GPL-3.0 code and weights) can be bundled and selected
  automatically when a GPU execution provider is present.
  (Note, 2026-12-14: this does not hold for RVM's released weights, whose
  training data's agreement limits models trained on it to non-commercial
  use; ADR-0028, amendment of 2026-12-14. GPL-3.0 weights without such a
  limit can still be bundled.)
- Bad, because GPL-2.0-**only** code and AGPL (Ultralytics) models remain
  unusable, and non-commercial weights (InsightFace, CrowdHuman heads) are
  unusable regardless of our license.
- Bad, because each release must offer corresponding source (we publish the
  tag before binaries) and ship all license texts (`cargo about`).
- License consequence: `deny.toml` allows GPL-2.0-or-later/GPL-3.0/LGPL in
  addition to permissive licenses; every `.rs` file carries an SPDX header.

### Confirmation

`cargo deny check licenses` passes with the allowlist in `deny.toml`;
release archives contain `LICENSE`, `THIRD_PARTY.md`,
`THIRD_PARTY_LICENSES.html` and model LICENSE/NOTICE files (checked by
`check-model-licenses.sh` and the release workflow).

## Pros and Cons of the Options

### MIT / MIT OR Apache-2.0

- Good, because it is the Rust ecosystem default and maximally reusable by others.
- Bad, because OBS, obs-backgroundremoval, AkVCam and RVM become
  "techniques only"; the research estimated this as the main cost driver.

### GPL-3.0-or-later (chosen)

- Good, because of the reuse described above; compatible with Apache-2.0.
- Bad, because of source-offer and license-bundling duties.

### Split permissive core + GPL driver processes

- Good, because the core stays permissive.
- Bad, because the "mere aggregation" boundary is legally delicate for a
  single installed product and complicates IPC; adds process management.

## More Information

- `reports/가림 캠 필터 공개코드 조사.md`, intro and §8 (licensing traps,
  Apache-2.0/GPLv2 incompatibility per FSF, Ultralytics AGPL).
- `research_notes/.../landscape_licensing_privacy.md`, `virtual_camera_capture.md`.
- Mac App Store is excluded as a consequence (GPL "no further restrictions"
  clause vs store terms, and third-party GPL code cannot be given an
  exception); see ADR-0003.
- Supersedes the MIT assumption in the earlier research notes.
