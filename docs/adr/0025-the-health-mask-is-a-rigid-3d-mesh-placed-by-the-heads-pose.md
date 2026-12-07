---
status: "proposed"
date: 2026-12-08
decision-makers: [maintainer]
consulted: [ADR-0004 (amendment of 2026-12-05 and its paragraph "The mask-ready gate's values"), ADR-0015, ADR-0017 (amendment of 2026-12-07), ADR-0024, docs/roadmap.md section 9, licensing.md, privacy-invariants.md]
informed: [contributors]
---


# The health mask is a rigid 3D mesh derived from MediaPipe's canonical face, placed by the head's pose and drawn on the CPU

## Context and Problem Statement

On 2026-12-04 the maintainer made the style 마스크 a health mask as worn in the pandemic ("코로나때 썼던 마스크를 넣어야 한단 말이야"), with the eyes visible, drawn in 3D only ("그냥 3d만 구현해! 2d그림 필요없어"), with fabric, sheen, shade and stitching. ADR-0004's amendment of 2026-12-05 decides what is sent when a mask cannot be trusted and leaves the mask's asset, drawing and final trust test to this ADR; ADR-0024 gives the landmarks and the head's pose. Merged and reached by no user: the mask's geometry (#420) and the mask-ready gate with turn bounds of 45 and 38.44 degrees (#423, #469), behind `RenderSettings::mask_hold`, which is false; the rasteriser is a draft pull request (#452). On 2026-12-08 the maintainer asked to finish the product and correct it from feedback ("일단 덮고가는건 어떻게 생각해? 제품 완성하고 거기서 피드백 주고 수정해도 될 것 같은데"). This ADR decides the first shape's asset, placement, hand-off, drawing and light, states what the style costs as measured, records the maintainer's answers and asks what is still open.

## Decision Drivers

- Invariant 1 and ADR-0004: a found face is never sent bare by accident; a mask that cannot be drawn gives way to a blur.
- Invariant 2: the least geometry crosses threads; nothing is kept. Invariant 5 and GPL-3.0 section 1: the preferred form for modification is shipped; Apache-2.0 section 4 for what is derived from MediaPipe.
- The look: "가로세로 절대비율을 지켜달라" (2026-12-04); a mask that flickers, glows or sits on a non-face fails the product's purpose as a bare face does.
- Speed: the style may be accepted on the M1's measurements (2026-12-04); "그냥 m1기준으로 정하자" (2026-12-07); the 2018-class laptop stays unmeasured.

## Considered Options

Each hard call, with the precedents read (commits in the notes) and where they disagree:

1. **Asset origin: own art, an adapted third-party model, or a mesh derived from a reference face.** Own art: MediaPipe's glasses (header only, no modelling source), jeeliz's masks (`.blend` sources beside them), Streamlabs' OBS facemask plugin (own, "All rights reserved" inside its files). Adapted third-party: MindAR's Sketchfab accessories (CC BY 4.0, a `license.txt` per folder, one missing), Webcamoid's 2D masks (CC0). Derived from MediaPipe's canonical face: MindAR's generated face data and FaceMeshFaceGeometry's vertices and UV textures, both with a URL comment only and no Apache text or change notice. No open project ships a 3D health mask. Garim derives its mesh from the canonical face and keeps Apache-2.0 section 4 in full, unlike the two derived precedents. Not settled by any precedent: whether a mesh draped over the canonical face (no vertex copied) is a derivative in law; Garim treats it as one.
2. **Occluder for the far side: a fixed ellipsoid, a decimated canonical head, or the live mesh.** MediaPipe and MindAR use the live mesh, jeeliz a fixed head, FaceMeshFaceGeometry the live mesh plus an ellipsoid skull. Garim takes the ellipsoid: the live mesh would put landmarks on the output thread, and the decimated head equalled it on 209 of 215 turned frames (on 6 it showed fewer far-side pixels, by at most 11).
3. **Pose filter or none.** MediaPipe filters landmarks before its pose (Tasks: One Euro, one face only); MindAR filters the face matrix; jeeliz blends output poses; OpenSeeFace filters nothing. Garim filters landmarks in the landmark stage (ADR-0024) and adds no pose filter; MindAR and jeeliz are the counter-precedents. Every candidate that met the jitter bar lagged hundreds of milliseconds or left the mask behind a moving head; the maintainer judged the unfiltered mask "별로 안거슬림" (2026-12-07).
4. **Turned faces: a bound on the read turn or a probe point.** No project read hides an effect past a yaw bound or tests a reference point: MediaPipe, MindAR and Snap rely on an occluder; jeeliz hides on detection probability with hysteresis; OpenSeeFace rejects fits on confidence and solver error. The bound is Garim's own, from measurement; the maintainer said "응" to it on 2026-12-08.
5. **Edge.** D3D and Vulkan define sparse rotated 4x patterns; tiny-skia a dense 4x4 grid; FreeType and Skia exact area; MediaPipe none; MindAR canvas MSAA. Garim takes the 4x rotated grid: exact area cannot be answered by a point query, and the point query must equal the raster.
6. **Depth.** euc and three.js's SoftwareRenderer keep a depth buffer; three.js's Projector sorts. Garim keeps depth per sample: the mask folds over itself.
7. **Blending.** tiny-skia blends stored values by default; llvmpipe goes linear for sRGB targets. Garim blends stored bytes, as its artwork does and as the judged emulation did.
8. **Light.** MediaPipe's effect renderer does no lighting; ARKit takes direction from the face and level and colour from the camera's exposure; ARCore's face sample scales by the frame's mean. Garim: a fixed light; the level constant in this first form (section 5).

## Decision Outcome

Chosen: a derived mesh generated by a committed program, rigid placement by the pose, the pose alone across threads, the ellipsoid, no pose filter, the turn bound, the 4x grid, per-sample depth, stored-byte blending, a fixed light at a constant level as the first form.

### 1. The asset (the dental shape)

- Two shapes, by the maintainer's word of 2026-12-08 ("5. 3단입체형(kf94), 덴탈형"): this ADR covers the dental shape; the three-panel shape follows before release by its own generator, a parametric mesh from patents' published dimensions (dimensions taken into Garim's own drawing, no figure copied; one source, US 11,684,096 B2, is a recent patent, a point for its licence review); its method and licence review are recorded in its amendment of this ADR.
- A regular grid of 2,415 vertices and 4,624 triangles with three maps of 512 x 388; positions, normals, tangents, UVs, per-vertex occlusion, triangles and cords. One numpy-only program with its own random stream and PNG writer makes it; two runs give identical bytes; it is committed beside its output, run by hand, and a test pins the hashes. The design proposes the mesh as a generated Rust source file and the three maps as PNG files under `assets/covers/`.
- It is a derived work: draped over MediaPipe's canonical face (Apache-2.0, "Copyright 2020 The MediaPipe Authors"); it carries that notice, a change line, the licence text in its folder and a `THIRD_PARTY.md` row. Where the generator reads the canonical face is the design's to settle: the repository's own copy (`crates/garim-vision/src/pose/canonical.rs`, with its `THIRD_PARTY.md` row) holds only 33 of the 468 vertices, so it suffices only if the drape needs no more; otherwise the pinned upstream file read by path, as now.
- Its constants are the mask's own (lengths, curve knots, fold shares, asymmetry, seeds), several measured from the maintainer's recording of their real mask; publishing them was allowed on 2026-12-06 ("6. 응"); no ratio of anyone's face is committed.
- It differs from the real mask: broader, softer folds; a smoothed side silhouette; a rounded top edge with no stitched band; mild static asymmetry; no print. The side folds stand for now ("7. 응 일단 가자", 2026-12-08).

### 2. Placement and hand-off

Rigid: one rotation, translation and scale from `face_pose`, no stretch to the jaw. Per masked face only the pose crosses to the output thread, with the lifetime of the rule sentence in section 7 (b) 4.1; no landmark leaves the inference thread. jeeliz hands over pose only; MediaPipe's Tasks result keeps the matrix and drops the mesh; OpenSeeFace sends both. The gate's own pose stays a per-frame value; `Readiness` stays two booleans.

### 3. Drawing

- On the CPU in `garim-render`: per pixel the nearest triangle at the centre and four sub-samples through the code the point query uses, so coverage equals `opaque_at` at every pixel; a fixed light at a constant level; a committed tone table; stored-byte blending; cords, not part of the opaque set; a work cap of 8 frames' pixels; no allocation per frame. Every refusal (not posed, outside the frame, too much work, no opaque pixel) draws the region's blur; an `Err` once drawing has begun gives the neutral frame.
- Chosen from blind sheets of 123 frames under the maintainer's delegation of 2026-12-06: no contact shadow (preferred 28:10 and 22:17); four sub-samples (no variant preferred); a constant level (beat following the scene 32:6 and 29:3). The judges were model instances; 89 of the 123 faces were enlarged.
- The hand-off slice must: test the "model errors" mode through `FrameCover`; draw all region blurs, then masks far to near; draw a mask only for a face that passed the nose-and-mouth test on the same pose and frame; not switch on before frames drawn with the fixed light have been looked at.

### 4. "Trusted", final form

A mask placed from this frame's landmarks is trusted when `mask_ready` says so and, once merged, the nose tip and mouth corners lie under `opaque_at` on the same pose with the eyes outside. `mask_ready` keeps a mask with a detection score of at least 0.6, a pose, the smaller eye distance at least 16 px, the five-point error at most 0.4845 and a read turn of at most 45 degrees; it starts one only with the pose's eye distance at least 13.5 px, the smaller eye distance at least 17.94 px, the error at most 0.283 and a read turn of at most 38.44. The nose-and-mouth test cannot catch a misread pose: on wc-tadoma-a's track 1, frames 494 to 524, the nose-tip landmark lies 5.6 to 15.4 px inside the mask while the nose's visible apex is past its edge. What the gate does not see is listed in `gate.rs`'s module doc.

### 5. The camera and the level

The gate's floors are pixels of the 1280x720 output; the capture enlarges a camera with no mode at that size, which lets a small face pass them with no more detail. The pose's assumed field of view is about 1.6 times too short in focal length for the maintainer's webcam, but it is not the cause of the under-turn (the read turn moved 1.0 to 2.2 degrees across the values tried). The constant level is the FIRST form, not the final one: the blind looks preferred it (2026-12-06), reversing the maintainer's wish of 2026-12-05 that the mask follow the light, and on 2026-12-08 they asked again for the brightness to follow the picture, properly done ("6. 마스크 밝기는 영상에서 밝기를 인식해서 되도록 하는 기능은 제대로 구현되었으면 좋긴 해. 관련된 연구가 분명히 있을텐데"). The researched direction is lightness anchoring: a white is judged against the brightest surface near it, so the mask should sit at or a little under that anchor, never far above (glow) nor well under (grey). A later slice keeps today's white as a ceiling and lowers it toward the scene's robust highlight only when it would glow, with a floor; not decided here.

### 6. Costs and limits, as measured

- **The chin.** Counted, not looked at: a face's chin is "uncovered" when ANY of the landmarks 152, 148, 377, 175, 199 is not under `opaque_at` on the product's pose. So counted, it was uncovered on 53 of 78 accepted frames of a labelled set of 96, 104 of 150 of a held-out sample, 69 of 285 of the maintainer's recordings, with the turn bounds of 55 / 48.44. Re-counted under 45 / 38.44: among frames the gate keeps, 46 of 70, 104 of 150 and 58 of 267; among frames masked when a mask must also have started, 38 of 62, 101 of 145 and 55 of 257. Only the one bit per face was kept, so whether only the chin's lower end (152) or more of the chin was uncovered cannot be told from these counts. The 53 of 78 was told to the maintainer on 2026-12-08; the question they answered named only the chin's lower end (section 7 (a)).
- **Nose and mouth points.** By settled labels (the per-coordinate median of three blind labels where two disagreed) no labelled point was bare on any accepted frame (held-out 0 of 143; Wilson upper bound 2.6 %; only the bands 80 to 150 px certify). Beside it: by the closed rule's first labels, 1 of 143 (wc-tadoma-a 512); in a sequential look at wc-tadoma-a track 1, frames 500, 502, 503, 508 and 513 bare by both lookers; on the second person, 25 looked frames with the nose's apex past the mask's edge.
- **The far side.** Re-counted on all 22,291 face-frames the gate keeps today (read turn at most 45 degrees): far-side pixels by read turn: 0 to 15 degrees p95 1 px, largest 7; 15 to 30: 3 and 13; 30 to 38.44: 18 and 23; 38.44 to 45: 25 and 335. Frames at 50 px or more: 11, all on one clip (one track, read turn 40.4 to 44.8 degrees, 82 to 335 px), of which 4 are masked when a mask must also have started (82 to 256 px). Under the old bounds of 55 / 48.44 it was 5 of 440 turned frames, with a four-frame flicker of 260 to 367 px on the same clip; those frames are no longer kept.
- **Jitter, no filter.** On seven still segments of the maintainer's recordings (about 10 fps) the mask's nose-bridge anchor moved 0.032 eye distances (p95 per frame) against 0.021 for ADR-0015's artwork centre; its outline 0.021 against the artwork's edge 0.047; mostly in-plane translation. At 30 fps, on two web stretches only: 0.008 and 0.003.
- **The turn bounds' cost.** A mask starts to 38.44 and is kept to 45 read degrees, about 32-35 and 36-41 true degrees on six turntable recordings. Of 785 frames masked between 38 and 55 read degrees under the old bounds on ten recordings, 372 stay masked; 250 of 1,230 frames lookers judged good lose the mask; held-out masked time falls from 663.5 to 653.8 of 820.5 person-seconds; a face past the bound is blurred or the picture stands. The maintainer will judge the blur by trying it ("3. 해보고 판단할게", 2026-12-08).
- **The limit on turned faces** (the limit itself accepted, section 7 (a)): stated in full in ADR-0004's paragraph "The mask-ready gate's values" and in the sentence asked in section 7 (b) 2. In replays through the whole pipeline at three detector delays with the present bounds no known such frame was shown; but on the first person no mask started at all (masked 0 of 10.4 s), so in practice one person was tested, over two windows of 14.4 s.
- **The nose margin.** On six turntable people (89 frames, 30 to 46 true degrees) the nose's foremost point lay inside the mask on all 85 scored frames; the margin is thin on two of six near 41 degrees (7.5 and 12.5 px) and falls to 3.0 px at 44 to 46.
- **Speed.** On the M1 under load (synthetic mesh, medians): one near face 4.2 ms, two 8.5 ms, a close face 19.4 ms, turned 60 degrees 4.8 ms. The budget criterion proposed is the repository's for the development Mac, a median under a third of a 30 fps period (11.1 ms), measured idle with the real mesh: the close face, under load, is above it. That criterion is a reading of "그냥 m1기준으로 정하자" (2026-12-07), not the maintainer's words.
- **Never measured:** the maintainer's own slow-turn recording; a 30 fps recording of a near face; real small faces beyond two people; the 2018-class laptop.

### 7. The maintainer's word

**(a) Already answered (2026-12-08, to a numbered list put in Korean).**
- The limit on turned faces: put as "옆으로 돌린 얼굴: 일부 얼굴(작거나 화질이 낮은 경우)에서, 고개를 깊이 돌릴 때 마스크가 코끝을 덮지 못하는 순간이 있을 수 있습니다. 그 화면이 잠시 멈춰서 남을 수 있습니다. 보통은 몇 초이고, "마지막 화면을 멈춰 두기" 설정에서는 최대 60초입니다."; answered "1. 멈춰도 괜찮아 얼마나 있다고". The limit itself is accepted: the explicit acceptance ADR-0004's paragraph and the roadmap ask for. The sentences that state it in the rule files are asked in (b) 2.
- The chin: put as "턱: 마스크가 턱의 아래쪽 끝까지는 덮지 않습니다."; answered "2. 응 알아". An acknowledgement; it becomes acceptance only with the approval of the sentence in (b) 2.
- "3. 해보고 판단할게": the blur past the turn bound goes ahead; theirs to revisit. "4. 알았어": a rare cover on a non-face is noted. "5." and "7.": section 1. "6.": section 5.

**(b) Asked with this ADR (each answered separately).**
1. *The asset.* May Garim bundle the dental mask as a mesh generated by a committed program by draping over MediaPipe's canonical face model (Apache-2.0; a derived work, with the notice, a change line, the licence text and a `THIRD_PARTY.md` row; read by `license-auditor`), the mesh as a generated Rust source file and its maps under `assets/covers/`, with the mask's own measured constants published as allowed on 2026-12-06 and no measurement of a face? Yes: the asset slice is designed and implemented. No: the Mask style stays without a 3D mask (faces are blurred under it). Their word of 2026-12-04, "직접 만드니까 너무 못생겼어", ruled out own-modelled shapes; no word of theirs on this mesh's look is recorded.
2. *The two invariant sentences.* May these two sentences be entered as written? Yes: they merge with this ADR. No: the maintainer's own wording is taken, and until then the hold stays off. The chin counts in section 6 mark a chin uncovered if any of five chin points is; whether more than the lower end shows cannot be told from them; the look at sent frames with the mask that ships will show it, and a wider gap comes back to the maintainer.
   - `privacy-invariants.md`, `Covered`, the health-mask sentence becomes: *"Under the health-mask style (ADR-0004's amendment of 2026-12-05, approved that day) a found face is covered by its mask (nose and mouth, and the chin down to the mask's lower edge, which may leave the chin's lower end uncovered; the eyes stay visible by design), or by a blur over its region, or the picture stands on a frame in which it was masked or blurred. One limit of this style was accepted by the maintainer on 2026-12-08 ("멈춰도 괜찮아 얼마나 있다고"; ADR-0025): a mask kept on a turned face can leave the nose uncovered. Such a frame is drawn so; it may stand for up to 11 seconds when that face is the only masked one and 1 second beside others, and under the face-lost setting "the last covered frame held still" it can be the frame that is held, for up to 60 seconds. It was found on two people with small camera faces, one of them enlarged 1.5 times by the capture, at read turns of 39 to 44 degrees and once at 28.9; the 25 frames looked at are a lower bound; the turn bound does not bound it, and only one such frame under 38 degrees was looked at; that no mask starts on such a frame was measured on those recordings, not shown in general; ten other recordings with larger faces do not show it absent. It is not on purpose: "show as is" stays the only setting under which a bare face is sent on purpose."*
   - `CLAUDE.md` invariant 1, its second sentence becomes: *"While a face is found it is covered; under the health-mask style that means its mask (nose and mouth, and the chin down to the mask's lower edge, which may leave the chin's lower end uncovered; the eyes stay visible by design), or a blur over its region, or the picture standing on a frame in which it was masked or blurred; a mask kept on a turned face can leave the nose uncovered; such a frame may stand for up to 11 seconds (1 second beside other masked faces) or be held for up to 60 seconds under "the last covered frame held still"; this is not on purpose (a limit the maintainer accepted on 2026-12-08; ADR-0025)."*
3. *The far side.* On frames the gate keeps today the far side shows at most 23 px up to a read turn of 38.44 degrees; between 38.44 and 45 its p95 is 25 px, and on one clip 4 masked frames show 82 to 256 px (section 6). May the ellipsoid stand with this cost? Yes: the asset slice goes on. No: the occluder is reworked first (the decimated canonical head equalled the ellipsoid on 209 of 215 turned frames, so another remedy would be needed).
4. *The other rule edits.* Each is answered on its own: yes enters it with this ADR; no to any one returns that one for the maintainer's wording.
   1. `privacy-invariants.md`, "No recognition, no templates", new item: *"For each masked face a pose (a rotation, a translation and a scale) travels with that frame's plan to the output thread; it is used only to draw its own frame, cleared when the plan is reused or a capture generation ends, overwritten when the plan is next built, and never read for another frame, logged, written or compared (ADR-0025)."*
   2. `licensing.md`, model weights: *"Canonical data from an Apache-2.0 MediaPipe asset that the product needs as constants is kept in Rust source with the upstream header and a change line, as `crates/garim-vision/src/pose/canonical.rs` (ADR-0025); `models/<name>/` is for weights loaded at run time."*
   3. `CLAUDE.md`, layout, `assets/covers/`, appended: *"; the health mask's maps, generated by Garim's program over MediaPipe's canonical face (derived; Apache-2.0 notice kept; ADR-0025)"*; that folder's README gains the same statement.
   4. ADR-0015, a note under its status: *"Superseded for the Mask style by ADR-0025 (2026-12-08): the mask is a 3D mesh placed by the head's pose. The emoji covers are unchanged."*
   5. ADR-0004's paragraph "The mask-ready gate's values": "What it leaves, and what is NOT yet approved" becomes "What it leaves, accepted by the maintainer on 2026-12-08 ("멈춰도 괜찮아 얼마나 있다고")", and its last-but-one sentence is replaced by a pointer to this ADR.

Accepting this ADR does not switch the hold on: the look at frames the product sent, with the mask that ships, comes first, with the roadmap's other conditions.

### 8. Not decided here

The switch of `mask_hold` and the roadmap's remaining conditions (the re-look at sent frames; the bowed and thrown-back clip set); the window's strings for the hold; the three-panel shape (an amendment); the level that follows the picture (section 5); the light's direction; the 63-degree field-of-view assumption; the bench budgets (set when measured idle with the real mesh); where the generator reads the canonical face; a draw error's `Restart` (behaves as `Retry` today).

### Not pursued now (finish first, correct from feedback, 2026-12-08)

- The forward-point variant of the nose-and-mouth test (two more kept frames refused at 39.3 and 42.7 read degrees; its cost unmeasured).
- More profile measurement; the bounds are measured again when a recording of the maintainer turning slowly, near and at two metres, exists.
- The landmark follower's restarts on turned faces (67 of 139 accepted face-frames at 45 degrees and more on the padded clips).

### Consequences

- Good, because only a pose crosses threads, the drawing and the trust test cannot disagree about "opaque", and the asset's source is shipped.
- Bad, because one shape until the amendment; Python remakes the asset; a rigid mask does not follow speech; the level does not yet follow the picture; the costs and the limit of section 6.
- License consequence: Apache-2.0 text in the maps' folder and in `scripts/package_asset_licences.sh`'s required list; one `THIRD_PARTY.md` row "modified by Garim"; no NOTICE (upstream has none). Some of the generator's scalars were first tuned while the drape ran on a CC BY model (numbers only; the generator reads no such file): for the licence audit.

### Confirmation

The asset's hashes, counts, UV range and full texture alpha; the package script failing without the new `LICENSE`; `license-auditor`. The raster's coverage equal to the point query at zero tolerance; an allocation test; bench rows with budgets. The nose-and-mouth test with the residual kept frames reported by name. The two mandatory failure tests repeated on the drawn mask; `privacy-reviewer` on each slice.

## Pros and Cons of the Options

- **An adapted CC BY model** (pg_4d's "Mask", from a third-party mirror): attribution and provenance through a copy; the derived rebuild matched its outline within 0.9 mm frontal. **Files alone** fail GPL-3.0's preferred form; **a Rust port regenerated in CI** costs more code than the precedents require.
- **A hybrid placement** stretches the mask with the jaw, refused on 2026-12-04; **the 478 points or an outline** across threads puts landmark geometry on the output side.
- **A pose filter**: the best candidate within one frame of lag missed the bar on near faces and raised the nose-and-mouth refusals from 31 to 651.
- **8x, 16x or exact area**: no judged gain; 8x and 16x shrink the opaque set by up to 0.40 and 0.64 % at turned poses. **A contact shadow** drew a wrong line or halo on 8 sheets. **A level following the frame's p90** "reads as a grey mask".

## More Information

Relates to ADR-0004 (the hold, "Trusted", the stand bounds, the gate's values and limit), ADR-0015 (superseded for 마스크), ADR-0017 (enlarging small cameras), ADR-0024 (landmarks, pose). The measurements were made outside the repository from 2026-12-05 to 2026-12-08 and are added to `research_notes/` with the first slice; no picture of a person enters the repository.
