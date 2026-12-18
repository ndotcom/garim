# Sources of the health mask (dental and three-panel shapes)

ADR-0025, section 1. The three-panel shape has its own section at the end,
with its own hashes. The hashes of the dental files below are pinned once, in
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
- **Continuity with the measured asset.** The committed mesh is a
  resampling of the surface measured in the D0b scoring (below, "The
  resampling"): 19 of its 69 rows and 25 of its 35 columns, 475 vertices
  and 864 triangles, each kept vertex's position, normal, tangent, map
  coordinate and baked occlusion bit for bit as in the measured file, and
  the three raw maps unchanged (they equal the measured PNGs decoded; the
  PNG viewing copies are byte for byte the measured files). The cords are
  set again on the resampled surface (below, "The cords").
- **A wrong input is refused.** With one byte appended to a copy of the
  `.pbtxt`, the generator exited with status 1 naming both hashes
  (7ba0a783… found, 55ca7c4c… expected) and wrote no output (2026-12-07).
- **Files opened.** The audit hook's list, Python's own library and numpy
  aside: this folder's `.pbtxt`, then the outputs in the out directory.
  Nothing else.

Recorded run of the generator with the resampling (2026-12-13): Python
3.12.13, numpy 2.5.5, macOS (Darwin 25.6.0, arm64), Apple M1; about 14 s. Two
runs into separate directories gave identical bytes (`hashes.txt` equal);
the three raw maps equal the committed ones; the mesh's six arrays, in the
frozen file's layout, equal the frozen file of the resampling byte for
byte (`the_mesh_is_the_frozen_resampling` pins its SHA-256).

## The resampling

The surface is computed on the full grid of 69 rows and 35 columns, as
before: the drape, its smoothing, the clearances and the soft folds run on
that grid. The shipped mesh keeps a subset of its lines (`KEPT_ROWS`,
`KEPT_COLS`) and one diagonal per kept cell (`KEPT_DIAGONALS`), the stored
result of a search made once, on 2026-12-13, and not repeated by the
generator: lines were dropped one at a time (a row, or a column with its
mirror), each time the line whose loss gave the smallest two-way cell
error (the full grid's vertices and triangle centroids in a merged cell
to its two new triangles, and points on the new triangles to the full
grid's triangles in the cell), until the triangle count reached a fifth of
the full grid's; always kept: the hem and top-edge rows, the three pleat
crease rows, the first, last and centre columns; each kept cell takes the
diagonal of smaller error. The search script and its logs are kept outside
the repository, with the frozen result. The maintainer chose this variant,
the coarsest of five shown with pictures and numbers.

Against the full grid: the largest surface distance 0.72 mm, RMS 0.165 mm;
the trust test's point query (`opaque_at` at every pixel centre, 1280x720,
the face at 36.5 cm) differs at the front pose at 93 of the full grid's
37,715 points (+21 / -72: the outline is slightly smaller at its edge);
pinholes: none at 46 poses, and none at the fourteen poses of
`the_dental_mask_has_no_pinhole_at_fourteen_poses`.

The trust test on real clips (54 clips, the product's detector, tracker,
landmark stage, pose and trust test; full grid against the resampling):
refusals 0.07 % (37/52963) against 0.07 % (38/52963); one face-frame's
verdict changed (masked, then refused; the head turned 30 to 38 degrees
and bowed more than 15), none the other way; switches per masked minute
6.74 against 6.74; on the frames where both pass, "eye corner or lower lid
under the mask" 18.26 % (3221/17644) against 18.37 % (3242/17644); on the
set `cy`, the nose margin's 5th percentile 0.432 against 0.421 of the eye
distance and the eyes' deepest point inside 0.238 against 0.234. The
labelled-set figures of ADR-0025 section 4 were not measured again: those
sets no longer exist.

## The cords

Each cord's tab is set on the shipped (resampled) mesh: at `TAB_FROM` of
its side edge's arc length, the position and vertex normal interpolated
between the edge's two kept vertices there, and `TAB_BEHIND` = 0.25 cm
behind the sheet along that normal (it was 0.1 cm, the cord's radius,
from a vertex of the full grid). On the resampled side edge a tab 0.1 cm
behind the sheet showed as light dots on the cloth at the outline. The
picture test of the cords (`mask_draw/tests.rs`, sixteen poses: the
fourteen of the pinhole test and the face at 36.5 cm turned 45 and 90
degrees) was run with each value tried; per pose, the cord pixels drawn
over the cloth, against the earlier mesh's (4, 4, 1, 3, 4, 2, 3, 0, 7, 2,
1, 7, 0, 0, 6, 11 at poses 0 to 15), and per cord the gap to the mask:

- 0.10: pixels over the cloth at poses 0 to 6, 8 to 11, 14 and 15 (2, 3,
  2, 2, 3, 1, 4, 6, 1, 1, 6, 6, 10), above the earlier mesh's at pose 2
  (2 against 1) and pose 6 (4 against 3); every gap 0.
- 0.15: one pixel over the cloth at pose 3 (the earlier mesh: 3); a gap
  of 1 pixel at pose 11 (16 cm, yaw 40), cord 2 (-x lower).
- 0.20: no pixel over the cloth; a gap of 1 pixel at pose 8 (16 cm, yaw
  -40), cord 0 (+x lower), and at pose 11, cord 2.
- 0.25: no pixel over the cloth and every gap 0 at all sixteen poses;
  the test asserts both.

From 0.15 on, the two upper cords draw no pixel beside the mask at pose 5
(36.5 cm, pitch -20). On the earlier mesh with its own cords (the asset
of 2,415 vertices, counted with the test's method with that mesh and its cords
compiled in), cord 1 (+x upper) drew 2 pixels there and cord 3 (-x upper)
none; the test allows that one cord, at that count, to be hidden now. A
cord's line moved by at most 0.164 cm from its earlier one, at the tab
(the tabs: 0.151, 0.164, 0.151 and 0.159 cm, cords 0 to 3).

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
| `TAB_BEHIND` (0.25) | Measured: the smallest value tried that keeps the cords off the resampled mesh's cloth ("The cords") |
| `KEPT_ROWS`, `KEPT_COLS`, `KEPT_DIAGONALS` | The stored result of the search in "The resampling" |
| `PROXY_C`, `PROXY_R` | The head proxy the drawing uses, centre (0, -0.75, -2.5), radii (7.15, 11.5, 6.9): an ellipsoid fitted to the canonical face's cheek and jaw vertices, less 0.5 cm |

History: the generator's numbers were first tuned while the drape ran on
"Mask" by pg_4d (https://sketchfab.com/3d-models/mask-be5338f386b9402a893aec066cef2e52,
CC BY 4.0). The mesh is a grid of Garim's own (kept lines of a regular grid) with its own texture
coordinates, and the generator reads no file of that model. The earlier
prototypes' flat sheet was measured on it. The constants that sheet set are
named in the table; no other number, and no material, of the model is
kept, as far as the trace of the prototypes' scripts and notes shows; a
number read from the model by hand would not show in that trace.
Intermediate prototypes also hung that model's fabric (mesh, texture,
pleat relief) and measured two other CC BY 4.0 models' cross-sections; no
file, array or texture of them was carried into the generator; its numbers
are Garim's own or listed above.

## The three-panel shape

ADR-0025, amendment of 2026-12-13. The mesh
`crates/garim-render/src/three_panel_mask/mesh.rs` (positions, normals,
tangents and triangles, and four ear cords; no maps, baked occlusion or
head proxy: the drawing gives it flat maps and the dental head proxy) is
generated by `crates/garim-render/tools/three_panel_maskgen.py` (numpy
only) from this folder's `.pbtxt`. The hashes of `mesh.rs`, the generator
and the `.pbtxt`, and of the mesh's four arrays (positions, normals,
tangents, triangles), are pinned once, in
`crates/garim-render/src/three_panel_mask/tests.rs`; they are not repeated
here. The build does not run the generator and CI does not run it.

The generator imports nothing of `maskgen.py`. The arithmetic of twelve of
its functions, the ones that build and sample the closed skin of the
canonical face, and of four more for the ear cords (below), is copied into
it (same expressions in the same order), so that this mesh does not move
when the dental generator is next changed:
`load_canonical` (as `load_landmarks`), `head_ellipsoid`, the z-buffer part
of `raster` with `raster_r` (as `zbuffer` and `radius_map`), `ellipse_se`
(as `ellipse_element`), `morph`, `_gauss_kernel`, `_conv_axis` and `blur`
(as `blur_axis`), `bilinear` and `cyl_sample` (as `StandIn.skin_radius`),
`to_cyl`, `from_cyl` and `skin_radius` (as `closed_skin`). They were copied
from `maskgen.py` as of commit `518d1c54eec92c06d5619ee884068a1552fd0283`
(the file as commit `7680791a4809eab2fcdb49c16e7d1c4ac09c8686` added it, `MASKGEN_PY_SHA256`
`cd73938704dc92f841144171548e2b86f92e2f27c3d9e96f5593ccd8d443dcfe`).

The ear cords (the generator's section 9) are made as `maskgen.py` makes
the dental mask's: the arithmetic of its `cord` (with its inner `push`),
`_push_out`, `Face.skin_smooth` with the height field `Face.__init__`
builds for it (720 samples over -12..12 cm; 60 grassfire passes falling
back 0.6 cm per cm; a blur of 3 samples), and `bilinear` is copied as
`cord`, `_push_out`, `CordFace` and `bilinear`, from `maskgen.py` at
commit `7680791a4809eab2fcdb49c16e7d1c4ac09c8686` (the same `MASKGEN_PY_SHA256` as above); its
`smoothstep(0.0, 0.2, t)` is the generator's `smooth01(t / 0.2)`, the same
expression. The constants `CORD_R`, `CORD_SAG`, `CORD_LIFT`, `CORD_N`,
`TAB_FROM`, `TAB_IN`, `ANCHOR_OFF`, `SKULL`, `JAW`, `OVAL_IDS`,
`FACE_MARGIN`, `OVAL_IN` and `OVAL_C` are that file's, same names and
values (origins in the dental table above); the anchors are the dental
mask's, off the canonical face's point 454 with x mirrored for the other
side. Only the tabs are this mask's: on the middle panel's side edge at
`TAB_FROM` of its length, `TAB_IN` in along the row and `TAB_BEHIND`
(0.25 cm) behind the cloth along its normal. `TAB_BEHIND` must exceed the
drawing's mask margin, `CORD_EPS_MASK` (0.12 cm), on this flat side
cell: at 0.1 cm (the dental `CORD_R`) the cords' first points showed as
dots on the panel at 45 and 90 degrees; 0.25, 0.30 and 0.35 did not, and
0.25 is the smallest of those.

Run from the repository root:

    python3 -I crates/garim-render/tools/three_panel_maskgen.py \
        --landmarks assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt \
        --rs crates/garim-render/src/three_panel_mask/mesh.rs

`--out <file>` writes the same mesh, without the cords, as a binary file
instead or as well (two little-endian u32 counts, then positions, normals
and tangents as f32, then triangles as u16).

Recorded run (2026-12-13, with the cords): Python 3.12.13, numpy 2.5.5,
macOS (Darwin 25.6.0, arm64), Apple M1; one `--rs` run took 6.7 s (with
other processes running; 1-minute load about 5).

- **Two runs, identical bytes.** Two runs with `--out` and `--rs` into a
  scratch directory; both outputs compared equal with `cmp`, and the
  `--rs` output equal to the committed `mesh.rs`. numpy's linear algebra
  makes equality a same-platform property; on another platform compare
  the hashes the test pins.
- **Continuity with the mesh that was measured.** The `--out` file equals,
  byte for byte, the mesh that was frozen and measured before it was
  committed (768 vertices, 1,252 triangles); adding the cords did not
  change it.
- **The cords are the ones that were measured.** The `CORDS` table equals,
  number for number (576 of 576), the table of the trial that the
  maintainer saw, which called `maskgen.py`'s own functions.
- **A wrong input is refused.** With one byte appended to a copy of the
  `.pbtxt`, the generator exited with status 1 naming both hashes
  (a6a5fa4e… found, 55ca7c4c… expected) and wrote no output.
- **Files opened.** The audit hook's list, Python's own library and numpy
  aside: the `.pbtxt`, then the outputs. Nothing else.

Recorded run (2026-12-18, the seat raised: `FRONT_Y`, `FRONT_Z` and
`UPPER_H` as in the table below): Python 3.12.13, numpy 2.5.5, macOS
(Darwin 25.6.0, arm64), Apple M1; one run with `--rs` and `--out` took 7.3
to 7.6 s.

- **Two runs, identical bytes.** Two runs into a scratch directory; the two
  `mesh.rs` and the two `--out` files compared equal with `cmp`, and the
  `mesh.rs` equal to the committed one.
- **The mesh that was measured.** Both outputs equal, byte for byte, the
  mesh of the same three values that was measured on the canonical face
  and on 54 clips before it was committed (ADR-0025, amendment of
  2026-12-18); its `--out` file's SHA-256 is
  `3fcfefce708075e56bb6a9da888faba4952bcc98185fd1c3461cd7d6d95e9ade`. The
  counts (768 vertices, 1,252 triangles) and the triangles' bytes are
  unchanged.
- **How the tests name vertices.** `POSITIONS` holds the middle, the upper
  and the lower panel in that order (vertices 0 to 159, 160 to 479, 480 to
  767), each as its +x half and then its mirror (x negated), each half row
  by row with 5 x 16 (middle), 8 x 20 (upper) and 9 x 16 (lower) kept
  vertices, column 0 on the centre line: a vertex is panel start + half x
  rows x columns + row x columns + column. The upper panel's centre column
  that `the_upper_panel_centre_column_is_4_21_cm` measures is therefore
  vertices 160 + 20 r for rows r = 0 (at the crease) to 7 (the free edge).

Where its constants come from (lengths in cm; the flat pattern's X runs
across from the centre line, V up). Of the flat pattern's sixteen
dimensions, nine are chosen by Garim (the middle panel's height, the
seams' centre rounding, the upper and the lower panel's heights, the upper
edge's cut, the hinge arc's ramp, the nose clip's length, the bridge bend's
place and the chin pleat), five are read from single published drawings of
two makers, neither named here (the middle panel's end height, where the
hinge arc leaves the seam, the arc's depth at the side, the upper and the
lower panel's level widths), one is the mean of five sources (the folded
width) and one follows a patent's words (the nose clip's place, a few
millimetres below the upper free edge; the clip and its length are drawn
on no mesh and do not enter the generator). `CLIP_FROM_TOP` (1.85 cm) is
not the clip's place: it is where the upper panel's columns bend over the
nose bridge, a chosen value that does enter the mesh (`column_bends`):

| Constants | Origin |
| --- | --- |
| `LANDMARKS_SHA256`, `CHIN_LANDMARK` (152) | The input's SHA-256 (any other is refused); a canonical vertex index |
| `ZC`, `TH0`, `TH1`, `YG0`, `YG1`, `NG`, `HEAD_C`, `HEAD_R`, `HEAD_SHRINK`, `NECK_R`, `CLOSE_TH`, `CLOSE_Y`, `SKIN_SMOOTH`, `PROXY_C`, `PROXY_R` | The dental generator's constants of the same names and values (the copied closed skin and head proxy); their origins are in the dental table above |
| `CORD_R`, `CORD_SAG`, `CORD_LIFT`, `CORD_N`, `TAB_FROM`, `TAB_IN`, `ANCHOR_OFF`, `SKULL`, `JAW`, `OVAL_IDS`, `FACE_MARGIN`, `OVAL_IN`, `OVAL_C`; `ANCHOR_LANDMARK` (454) | The dental generator's cord constants, same names and values (origins in the dental table above); 454 is the canonical point the dental anchors are set off |
| `TAB_BEHIND` (0.25) | Measured: the smallest of 0.1, 0.25, 0.30 and 0.35 cm at which no cord shows as a dot on the panel (it must exceed the drawing's `CORD_EPS_MASK`, 0.12 cm) |
| `HALF_WIDTH` (10.33, a folded width of 20.66 cm) | The mean of five sources' widths of folded three-panel masks (202, 205, 208, 208 and 210 mm); the 205 is a published mean width taken for a drawing that has no scale |
| `MIDDLE_H` (7.25) | Chosen: so that the middle panel's visible height on the canonical face matched a worn mask's; below every source's height and below the published range 75 to 85 mm (Oh and Suh 2022, cited in the dental table); inside the "most preferred" central height of US 6,123,077, 70 to 80 mm |
| `MIDDLE_END_H` (4.6) | Read from a single published drawing |
| `SEAM_ROUND` (1.9) | Chosen (the seams' centre kink rounded); the reason for the value is not recorded |
| `UPPER_H` (4.765) | Chosen on 2026-12-18 so that the draped length at the centre stays what it was (4.21 cm) with the seat 0.97 cm higher, on the maintainer's word that the panel must not be longer: the upper panel's draped centre column measures 4.21 cm from the crease to the free edge, as with the earlier value 5.0, which was chosen at the low end of three published drawings (50, 51, 55 mm) for the eyes' clearance. The flat pattern's upper panel is 47.65 mm at the centre, below those drawings and below US 6,123,077's "most preferred" upper member (50 to 60 mm); the maintainer asked that the mask be moved up and not lengthened (in their words, "마스크를 올리라고 했지 마스크를 위로 늘리라고는 안했어" and "늘어나지 않았으면 좋겠는데") |
| `LOWER_H` (4.4) | Chosen at the low end of three published drawings (44, 51, 55 mm) |
| `FRONT_Y` (-0.83), `FRONT_Z` (7.92) | Where the upper seam's centre sits on the canonical face. Raised by 0.97 cm from -1.8 on 2026-12-18 at the maintainer's request that the second shape sit higher (it looked to them as if it sat too low on the face) and their choice of 0.97 cm from pictures of several heights; `FRONT_Z` (from 7.9): at the raised seat the value nearest 7.9 that kept the cloth's distance from the nose tip (landmark 4) within 0.01 cm of its earlier 0.244 cm was 7.82, at which the drape's sections met the face's stand-in at their first sample; it was raised in steps of 0.05 cm to the first value at which none did, 7.92. With this seat the chin's tip shows below the mask on the canonical face, which the maintainer accepted, and two slivers of a few pixels show at a frontal face about 10 cm from the camera, which they accepted from the picture (ADR-0025, amendment of 2026-12-18) |
| `UPPER_END_H`, `LOWER_END_H`, `CREASE_END_H` (1.9) | The hinge arc's depth at the side, read from a single published drawing; the outer panels' side edges are set equal to it |
| `UPPER_FLAT` (8.0), `LOWER_FLAT` (14.2) | Each read from a single published drawing |
| `CREASE_FROM` (2.2), `CREASE_TO` (10.33) | Where the hinge arc leaves the seam, read from a single published drawing; it ends at the side |
| `CREASE_RAMP` (0.15) | Chosen: the arc leaves the seam without a kink |
| `END_GAP` (0.06) | Chosen: the welded strip lies three layers of cloth off the middle panel |
| `EDGE_CUT_DROP`, `EDGE_CUT_IN`, `EDGE_CUT_OUT` | Chosen: the upper free edge lowered so that the worn front outline matched a worn mask's |
| `UPPER_FOLD`, `CLIP_FROM_TOP`, `CLIP_SPAN`, `CLIP_BEND`, `CLIP_HALF`, `CLIP_FADE`, `FLANK_*`, `SPLAY*` | The worn form, shaped by eye against photographs of such masks worn: the upper panel's fold angles, the bend over the nose bridge (1.85 cm below the free edge, chosen), the flank's turn and the columns' splay |
| `LOWER_FOLD`, `PLEAT_*` | Draped on the canonical face: the lower panel's folds opened until no chin point of the face came through; the pleat placed at the canonical chin tip |
| `DRAPE_CENTRE_Z`, `DRAPE_GAP`, `FRONT_R_TOP`, `FRONT_R_BOTTOM`, `HEADING_SIGMA`, `ACROSS_SIGMA`, `TILT`, `GAP`, `PRESS_UPPER`, `PRESS_LOWER`, `DRAPE_WEIGHT`, `DRAPE_ROUNDS`, `SETTLE_UPPER`, `SETTLE_LOWER`, `PIN_FROM`, `CHIN_FILL` | Drape and seating parameters on the canonical face, chosen against checks on it. Measured on the committed mesh: the nose's landmarks at least 2.91 mm from the cloth (at landmark 4); the top edge 1.085 cm or more below the lower eyelids and 0.939 cm below the inner eye corners (by the rule of `three_panel_mask/tests.rs`); the lower edge 0.527 cm above the chin's lowest point (landmark 152); of the 468 landmarks, four (352 and 123 at the cheeks, 171 and 396 at the jaw) come through the cloth by the ray rule of `three_panel_mask/tests.rs` (along one of four directions, the first triangle a landmark's ray meets is met on its outer face), and none of the four shows inside the mask's outline seen from the front |
| `MIDDLE_COLS`, `MIDDLE_ROWS`, `SEAM_SAMPLES`, `BODY_COLS`, `BODY_ROWS`, `SECTION_SAMPLES`, `SECTION_HEIGHTS`, `TIE_X`, `TIED_COLS`, `WELD_COLS` | Working-grid resolution and the columns the panels share, chosen |
| `KEPT` | The grid lines the mesh keeps: the coarsest of five samplings shown to the maintainer on 2026-12-13, with one row and one column of the middle panel put back where the upper panel lies less than a millimetre behind it |

The joint (each outer panel welded to the middle panel along its straight
edge, the hinge arc and the corners, the arc being the hinge) is read from
two patents, KR 10-0966272 B1 and US 6,123,077 A; it is a topology, not a
number. No photograph, drawing or file of any mask is in the repository or
read by the generator.
