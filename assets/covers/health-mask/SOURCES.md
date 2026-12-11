# Sources of the health mask (dental shape)

ADR-0025, section 1. The hashes of every file below are pinned once, in
`crates/garim-render/src/dental_mask/tests.rs`
(`the_committed_asset_has_the_pinned_hashes`); they are not repeated here.

## The input

`geometry_pipeline_metadata_landmarks.pbtxt` is MediaPipe's canonical face
model, `mediapipe/modules/face_geometry/data/geometry_pipeline_metadata_landmarks.pbtxt`
at https://github.com/google-ai-edge/mediapipe, commit
`dd1d0716a979cc3c94803df6c65c0cde3c53726e`, copied byte for byte (117,675
bytes, its Apache-2.0 header intact). The generator reads it from this folder and refuses any other SHA-256. It
is not built into the program; it is here because the mesh is generated
from it (GPL-3.0 section 1, Corresponding Source).

## The generator and how it was run

`crates/garim-render/tools/maskgen.py` (numpy only; its own random stream
and PNG writer). The build does not run it and CI does not run it. Run
from the repository root:

    GARIM_MASKGEN_OUT=<a scratch directory> python3 -I crates/garim-render/tools/maskgen.py

`GARIM_MASKGEN_OUT` is required: without it the program exits before it
writes anything, so no output lands inside the repository. Then copy
`<out>/mask_mesh.rs` to `crates/garim-render/src/dental_mask/mesh.rs`
and `<out>/dental_detail.rgba`, `dental_horizon.rgba`, `dental_albedo.gray`
into this folder. The out directory also gets PNG viewing copies of the
maps, `mask.npz` (everything read back from the shipped files), `hashes.txt`
and `open_log.txt`; none of these are committed.

Recorded run (2026-12-07): Python 3.12.13, numpy 2.5.5, macOS (Darwin
25.6.0, arm64), Apple M1; about 14 s.

- **Two runs, identical bytes.** The generator was run twice into
  separate directories; every output (`mask_mesh.rs`, the three raw maps,
  the three PNGs, `mask.npz`) compared equal with `cmp`, and equal to the
  committed files. numpy's linear algebra makes equality a same-platform
  property; on another platform compare the hashes the test pins.
- **Continuity with the measured asset.** The asset is the one measured
  in the D0b scoring, not a regeneration of a changed design: from its
  `//! The 3D dental mask` line on, `mesh.rs` equals the measured file with
  `const` written `static` for the seven large arrays, the map origin
  constant removed and the two head-proxy constants added; the three raw
  maps equal the measured PNGs decoded (the PNG viewing copies are byte
  for byte the measured files, and `mask.npz`, which reads the maps back
  from the raw files, is byte for byte the measured `mask.npz`).
- **A wrong input is refused.** With one byte appended to a copy of the
  `.pbtxt`, the generator exited with status 1 naming both hashes
  (7ba0a783… found, 55ca7c4c… expected) and wrote no output (2026-12-07).
- **Files opened.** The audit hook's list, Python's own library and numpy
  aside: this folder's `.pbtxt`, then the outputs in the out directory.
  Nothing else.

## Where the constants come from

Lengths in cm in the canonical face's frame (x right, y up, z out of the
face).

| Constants | Origin |
| --- | --- |
| `SHEET_HALF_W` (8.6, a sheet 17.2 cm wide) | The earlier prototypes' sheet width, 17.22 cm (measured on "Mask" by pg_4d, CC BY 4.0, at the scale below), rounded to 17.2; consistent with published widths of flat pleated ear-loop masks: manufacturer data sheets 175 to 176 mm (a manufacturer's technical data sheet of 2024, read then and not named here), Korean large flat three-pleat masks 173 to 175 mm (Oh and Suh 2022, Res. J. Costume Culture 30(4):495-512, doi:10.29049/rjcc.2022.30.4.495, table 3), a US federal description at least 165 mm (A-A-54372A) |
| `SHEET_H` (13.0) | A round number taken from the earlier prototypes' sheet: "Mask" by pg_4d (CC BY 4.0), scaled so that its mean arc width across the face is 17.5 cm (Garim's choice), has a flat sheet 17.22 cm wide and 13.04 cm tall; 13.0 rounds that height. One dimension; no material of the model |
| `GRID_*`, `EXTRA_COLS`, `UK`, `FAN_U` | Mesh resolution and station positions, chosen |
| `TOP_KX`, `TOP_KY`, `TOP_REF_*`; `COL_LEN_*`, `FOLD_LEN` | Placement: how high the mask's top edge sits and how long it is to the turn under the chin. Fitted on the wearer (the maintainer's own mask, worn) and published as they are by the maintainer's word of 2026-12-07 ("b. 지금으로"); the committed numbers are placements on the canonical face, nothing else of that fit is published; the last knot of `TOP_KX`, 8.61, is the earlier prototypes' sheet's half-width |
| `FOLD_ANG`, `FOLD_R`, `FOLD_SIDE`, `ROW_STRETCH` | Fitted or chosen: tuned against photographs of such masks while the drape still ran on that model's mesh (the prototypes); `ROW_STRETCH` was chosen so that the surface's width came back to the sheet's width |
| `FAN_S`, `CLOTH`, `ASYM` | Fold shares, fold steps and widths, left-right differences: shares and steps of the mask itself, read from pictures of the real mask |
| `ASYM_SEED`, `SOFT_SEED`, `WRINKLE_SEEDS`, `TONE_SEEDS` | Chosen (the first two so that the draws' signs match the reviewed look) |
| `GAP`, `CLEAR`, `NECK_R`, `CLOSE_*`, `SKIN_SMOOTH`, `T_*`, `ZC`, `TH*`, `YG*`, `NG`, `NC`, `R_REF`, `OVAL_IDS`, `FACE_MARGIN`, `OVAL_*` | Drape parameters on the canonical face; the ids are canonical vertex indices |
| `BAKE_TEXEL`, `MAP_W`, `ALBEDO_RANGE`, `AO_*`, `CORD_R`, `CORD_SAG`, `CORD_LIFT`, `CORD_N` | Bake and look parameters, chosen |
| `JAW` | An ellipsoid fitted to the canonical face's lower face oval |
| `SKULL`, `HEAD_C`, `HEAD_R` | A head ellipsoid sized from a population figure (bitragion breadth about 14.5 cm; L. G. Farkas (ed.), Anthropometry of the Head and Face, 2nd ed., Raven Press, 1994; the two figures (bitragion breadth about 14.5 cm; tragion to nasion about 12 cm) are round adult values as recorded in the project's working notes; the page was not recorded) |
| `ANCHOR_OFF` | Offsets from the canonical face's side point 454 (mirrored for 234), with a population figure for the depth of the tragion behind the nasion (tragion to nasion about 12 cm, less the half-width; L. G. Farkas (ed.), Anthropometry of the Head and Face, 2nd ed., Raven Press, 1994; the two figures (bitragion breadth about 14.5 cm; tragion to nasion about 12 cm) are round adult values as recorded in the project's working notes; the page was not recorded) |
| `HEAD_SHRINK` (0.97), `TAB_FROM` (0.08, 0.92), `TAB_IN` (0.3) | Garim's own settings; the reason for the values is not recorded |
| `PROXY_C`, `PROXY_R` | The head proxy the drawing uses, centre (0, -0.75, -2.5), radii (7.15, 11.5, 6.9): an ellipsoid fitted to the canonical face's cheek and jaw vertices, less 0.5 cm |

History: the generator's numbers were first tuned while the drape ran on
"Mask" by pg_4d (https://sketchfab.com/3d-models/mask-be5338f386b9402a893aec066cef2e52,
CC BY 4.0). The mesh is a regular grid of Garim's own with its own texture
coordinates, and the generator reads no file of that model. The earlier
prototypes' flat sheet was measured on it. The constants that sheet set are
named in the table; no other number, and no material, of the model is
kept, as far as the trace of the prototypes' scripts and notes shows; a
number read from the model by hand would not show in that trace.
Intermediate prototypes also hung that model's fabric (mesh, texture,
pleat relief) and measured two other CC BY 4.0 models' cross-sections; no
file, array or texture of them was carried into the generator; its numbers
are Garim's own or listed above.
