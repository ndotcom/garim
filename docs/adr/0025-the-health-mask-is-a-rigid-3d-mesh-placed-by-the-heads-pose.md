---
status: "accepted"
date: 2026-12-07
decision-makers: [maintainer]
consulted: [ADR-0004 (amendment of 2026-12-05 and its paragraph "The mask-ready gate's values"), ADR-0015, ADR-0017 (amendment of 2026-12-07), ADR-0024, docs/roadmap.md section 9, licensing.md, privacy-invariants.md]
informed: [contributors]
---


# The health mask is a rigid 3D mesh derived from MediaPipe's canonical face, placed by the head's pose and drawn on the CPU

## Context and Problem Statement

On 2026-12-04 the maintainer made the style 마스크 a health mask as worn in the pandemic ("코로나때 썼던 마스크를 넣어야 한단 말이야"), with the eyes visible, drawn in 3D only ("그냥 3d만 구현해! 2d그림 필요없어"), with fabric, sheen, shade and stitching. ADR-0004's amendment of 2026-12-05 decides what is sent when a mask cannot be trusted and leaves the mask's asset, drawing and final trust test to this ADR; ADR-0024 gives the landmarks and the head's pose. Merged and reached by no user: the mask's geometry (#420) and the mask-ready gate with turn bounds of 45 and 38.44 degrees (#423, #469), behind `RenderSettings::mask_hold`, which is false; the rasteriser is a draft pull request (#452). On 2026-12-07 the maintainer asked to finish the product and correct it from feedback ("일단 덮고가는건 어떻게 생각해? 제품 완성하고 거기서 피드백 주고 수정해도 될 것 같은데"). This ADR decides the first shape's asset, placement, hand-off, drawing and light, states what the style costs as measured, records the maintainer's answers and asks what is still open.

## Decision Drivers

- Invariant 1 and ADR-0004: a found face is never sent bare by accident; a mask that cannot be drawn gives way to a blur. [2026-12-21: until the hold's first mask; after it, to the frame as it is (ADR-0004's amendment of 2026-12-21). (Entered by the coordinator; wording to be reviewed by the maintainer.)]
- Invariant 2: the least geometry crosses threads; nothing is kept. Invariant 5 and GPL-3.0 section 1: the preferred form for modification is shipped; Apache-2.0 section 4 for what is derived from MediaPipe.
- The look: "가로세로 절대비율을 지켜달라" (2026-12-04); a mask that flickers, glows or sits on a non-face fails the product's purpose as a bare face does.
- Speed: the style may be accepted on the M1's measurements (2026-12-04); "그냥 m1기준으로 정하자" (2026-12-07); the 2018-class laptop stays unmeasured.

## Considered Options

Each hard call, with the precedents read (commits in the notes) and where they disagree:

1. **Asset origin: own art, an adapted third-party model, or a mesh derived from a reference face.** Own art: MediaPipe's glasses (header only, no modelling source), jeeliz's masks (`.blend` sources beside them), Streamlabs' OBS facemask plugin (own, "All rights reserved" inside its files). Adapted third-party: MindAR's Sketchfab accessories (CC BY 4.0, a `license.txt` per folder, one missing), Webcamoid's 2D masks (CC0). Derived from MediaPipe's canonical face: MindAR's generated face data and FaceMeshFaceGeometry's vertices and UV textures, both with a URL comment only and no Apache text or change notice. No open project ships a 3D health mask. Garim derives its mesh from the canonical face and keeps Apache-2.0 section 4 in full, unlike the two derived precedents. Not settled by any precedent: whether a mesh draped over the canonical face (no vertex copied) is a derivative in law; Garim treats it as one.
2. **Occluder for the far side: a fixed ellipsoid, a decimated canonical head, or the live mesh.** MediaPipe and MindAR use the live mesh, jeeliz a fixed head, FaceMeshFaceGeometry the live mesh plus an ellipsoid skull. Garim takes the ellipsoid: the live mesh would put landmarks on the output thread, and the decimated head equalled it on 209 of 215 turned frames (on 6 it showed fewer far-side pixels, by at most 11).
3. **Pose filter or none.** MediaPipe filters landmarks before its pose (Tasks: One Euro, one face only); MindAR filters the face matrix; jeeliz blends output poses; OpenSeeFace filters nothing. Garim filters landmarks in the landmark stage (ADR-0024) and adds no pose filter; MindAR and jeeliz are the counter-precedents. Every candidate that met the jitter bar lagged hundreds of milliseconds or left the mask behind a moving head; the maintainer judged the unfiltered mask "별로 안거슬림" (2026-12-07).
4. **Turned faces: a bound on the read turn or a probe point.** No project read hides an effect past a yaw bound or tests a reference point: MediaPipe, MindAR and Snap rely on an occluder; jeeliz hides on detection probability with hysteresis; OpenSeeFace rejects fits on confidence and solver error. The bound is Garim's own, from measurement; the maintainer said "응" to it on 2026-12-07.
5. **Edge.** D3D and Vulkan define sparse rotated 4x patterns; tiny-skia a dense 4x4 grid; FreeType and Skia exact area; MediaPipe none; MindAR canvas MSAA. Garim takes the 4x rotated grid: exact area cannot be answered by a point query, and the point query must equal the raster.
6. **Depth.** euc and three.js's SoftwareRenderer keep a depth buffer; three.js's Projector sorts. Garim keeps depth per sample: the mask folds over itself.
7. **Blending.** tiny-skia blends stored values by default; llvmpipe goes linear for sRGB targets. Garim blends stored bytes, as its artwork does and as the judged emulation did.
8. **Light.** MediaPipe's effect renderer does no lighting; ARKit takes direction from the face and level and colour from the camera's exposure; ARCore's face sample scales by the frame's mean. Garim: a fixed light; the level constant in this first form (section 5).

## Decision Outcome

Chosen: a derived mesh generated by a committed program, rigid placement by the pose, the pose alone across threads, the ellipsoid, no pose filter, the turn bound, the 4x grid, per-sample depth, stored-byte blending, a fixed light at a constant level as the first form.

### 1. The asset (the dental shape)

- Two shapes, by the maintainer's word of 2026-12-07 ("5. 3단입체형(kf94), 덴탈형"): this ADR covers the dental shape; the three-panel shape follows before release by its own generator, a parametric mesh modelled by Garim from patents' published dimensions (dimensions taken into Garim's own drawing, no figure copied; one source, US 11,684,096 B2, is a recent patent, a point for its licence review), which the maintainer confirms before it enters ("c. 해도 됨. 컨펌은 받아", 2026-12-07); its method and licence review are recorded in its amendment of this ADR.
- A regular grid of 2,415 vertices and 4,624 triangles (resampled to 475 and 864 by the amendment of 2026-12-13 on the dental mesh, below) with three maps of 512 x 388; positions, normals, tangents, UVs, per-vertex occlusion, triangles and cords. One numpy-only program with its own random stream and PNG writer makes it; two runs give identical bytes; it is committed beside its output, run by hand, and a test pins the hashes. The mesh is a generated Rust source file in `garim-render` and the three maps raw 8-bit files under `assets/covers/health-mask/`, embedded at compile time with `include_bytes!` (`garim-render` has no image decoder; embedded-graphics embeds its generated raw glyph images the same way).
- It is a derived work: draped over MediaPipe's canonical face (Apache-2.0, "Copyright 2020 The MediaPipe Authors"); it carries that notice and a change line; its folder holds, as the Noto Emoji folder does, a short `LICENSE` notice naming the files, "Copyright 2020 The MediaPipe Authors" and that the mesh and maps are modified by Garim, with the full Apache text in `LICENSE-2.0.txt` (the licence audit's layout; D2's design is corrected to match); and it has a `THIRD_PARTY.md` row. The generator reads MediaPipe's canonical face file itself, committed unmodified beside the maps with its header, licence text and hash: the drape needs all 468 vertices and 898 triangles, and the repository's `canonical.rs` holds 33 of the 468 (MindAR commits the same model beside its generator).
- `garim-render` exposes the dental shape through one function, `MaskShape::dental()`, whose value both the trust test (`MaskShape::covers`) and the drawing take; the shape's data stay crate-private. The head proxy is the ellipsoid the measurement used, centre (0, -0.75, -2.5) cm and radii (7.15, 11.5, 6.9) cm, fitted to the canonical face's cheek and jaw vertices less 0.5 cm; the generator writes it beside the mesh.
- Its constants are the mask's own (lengths, curve knots, fold shares, asymmetry, seeds), several measured from the maintainer's recording of their real mask; publishing them was allowed on 2026-12-06 ("6. 응"). Two groups place the mask on the face (its top edge below the eye line, its length to the chin) and were fitted on the maintainer's own face; they are committed as centimetres on the canonical face, but read with the statement that the mask was fitted to end at the wearer's chin they may give a rough estimate of one ratio of the maintainer's face (eye line to chin over eye distance), not checked against the ordinary adult range. The maintainer was told this and chose to keep the mask and publish these constants as they are ("b. 지금으로", 2026-12-07; the publication confirmed the same day, "응", section 7 (a)); a variant re-anchored to the canonical face was explored in scratch and its overview picture sent to the maintainer on 2026-12-07, and the present form was chosen (section 7 (a)).
- Lineage and size: the mask is generated as it is today ("b. 지금으로"). Its width, 17.2 cm, lies inside published sizes of flat pleated masks (data sheets 175 to 176 mm; Korean large flat masks 173 to 175 mm; a US federal description at least 165 mm), searched instead of a ruler measurement ("a. 그정도는 검색을 해", 2026-12-07). Its height (13.0 cm, the extent as worn with the pleats partly open), the loop tabs' positions and the head proxy's shrink are Garim's own values as generated. These numbers were first tuned while the drape ran on an earlier CC BY 4.0 model ("Mask" by pg_4d); on the facts recorded the licence audit found the asset is not Adapted Material of that model (a regular grid built from scratch, 2,415 vertices against the model's 24,800 (475 since the amendment of 2026-12-13 on the dental mesh); no file of the model read by the generator), so there is no CC BY row, and the asset's `SOURCES.md` carries one history sentence naming the model.
- It differs from the real mask: broader, softer folds; a smoothed side silhouette; a rounded top edge with no stitched band; mild static asymmetry; no print. The side folds stand for now ("7. 응 일단 가자", 2026-12-07).

### 2. Placement and hand-off

Rigid: one rotation, translation and scale from `face_pose`, no stretch to the jaw. Per masked face only the pose crosses to the output thread, with the lifetime of the rule sentence in section 7 (a); no landmark leaves the inference thread. jeeliz hands over pose only; MediaPipe's Tasks result keeps the matrix and drops the mesh; OpenSeeFace sends both. The gate's own pose stays a per-frame value; `Readiness` stays two booleans.

### 3. Drawing

- On the CPU in `garim-render`: per pixel the nearest triangle at the centre and four sub-samples through the code the point query uses, so coverage equals `opaque_at` at every pixel; a fixed light at a constant level; a committed tone table; stored-byte blending; cords, not part of the opaque set; a work cap of 8 frames' pixels; no allocation per frame. Every refusal (not posed, outside the frame, too much work, no opaque pixel) draws the region's blur; an `Err` once drawing has begun gives the neutral frame. [Decided 2026-12-09: asked whether the 3D mask should take the colour the user picks under "마스크 색" (1, recommended; pictures of each colour shown first), the maintainer answered "1. 1 2. 1": the mask takes the chosen colour. The fixed light and the level rule are unchanged. The change is a separate pull request: decided; not built at this writing. (Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)] [Built 2026-12-09 (`garim-render`, `mask_colour`): the base colour is the judged off-white scaled per channel by the ratio of the picked value's sRGB decode to that of the White swatch (`MASK_WHITE`, f7f8f9), so White draws the same picture as before, bit for bit, and every other colour shifts by White's own tint (ratios 0.946 red, 0.920 green, 0.903 blue). It is a base-colour factor whose identity is the palette's White, multiplied in linear light (glTF 2.0 `Specification.adoc` @5fee79829eb7 L2678, L2711; three.js @4ac024e9b51e `map_fragment.glsl.js` L14, `Color.js` L205, L213), applied as per-channel RGB white gains (darktable `src/iop/temperature.c` @58b30203c7f3 L542, L1502-1505; LibRaw @09ae0866fbbb `postprocessing_utils.cpp` L159, L173). Colour management adapts in a cone space instead (Filament `ColorGrading.cpp` @e991012951f8 L457-459, L471; LittleCMS `cmswtpnt.c` @5fc56f3e9890 L224-230): more exact for saturated hues, not taken for an 8 % near-uniform change. The light and the level rule are unchanged. Known looks: the mask reads darker than its swatch (about 70 to 85 % of it on the lit panels: shading); on Black the pleats are low in contrast; the flat artwork mask draws the swatch itself, about 8 % brighter. Pictures of the six colours at 1280x720 were put to the maintainer that day. (Coordinator; wording to be reviewed by the maintainer.)]
- Chosen from blind sheets of 123 frames under the maintainer's delegation of 2026-12-06: no contact shadow (preferred 28:10 and 22:17); four sub-samples (no variant preferred); a constant level (beat following the scene 32:6 and 29:3). The judges were model instances; 89 of the 123 faces were enlarged.
- The hand-off slice must: test the "model errors" mode through `FrameCover`; draw all region blurs, then masks far to near; draw a mask only for a face that passed the nose-and-mouth test on the same pose and frame; not switch on before frames drawn with the fixed light have been looked at. [2026-12-09: the maintainer looked at the product's picture with the hold on in a trial build (`Garim-0.0.1-mask3d-trial.zip`, on their own Mac) and chose to switch it on: asked whether (가) they had seen the trial ZIP and the hold is switched on for 0.1.0, or (나) they had not seen it yet and would decide later, they answered "1. 좋아 2. 가". No agent or looker has yet looked at frames of a release host with default settings; that look is still owed before the switch and is in the switch's plan. (Coordinator, 2026-12-09; wording to be reviewed by the maintainer.)]

### 4. "Trusted", final form

A mask placed from this frame's landmarks is trusted when `mask_ready` says so and, once merged, the trust test passes. The trust test checks three points. It reads the detector's own points, as ADR-0004's sentence on "Trusted" says: the detector's nose point and two mouth-corner points of this frame must each lie in a pixel the mask covers fully, on the pose fitted to the face's landmarks; the eyes are not checked (the maintainer, 2026-12-07, "e. 가"), and what the shipped mask measured over the eyes is stated in section 6. Measured with the turn bounds of 45 / 38.44 on the same accepted face-frames, the detector's points refuse 18 (1 of 2,747 in-sample, 14 of 16,759 held-out, 3 of 2,785 small faces), the landmarks' nose tip and mouth corners 27 (4 / 23 / 0); the detector's points refuse 1 of 1,038 frames lookers judged good and 1 looked bare or unsettled; switches per masked minute 11.26 / 12.66 / 7.57 against 11.03 / 12.55 / 7.57 without the test. What the detector source costs: its nose point left the mask on five frames turned 38 to 45 read degrees with the head bowed 25 to 29 degrees (refused, so blurred); past the gate's turn it sits on the nose bridge, where it would pass a short mask, and within 45 degrees such a pass is not shown on these clips and not ruled out. An eyes check (the eye points outside the mask) failed every rule set for it: refusals added on 18.09 / 7.39 / 1.11 % of accepted face-frames (limit 0.5 %), 82 looked-good frames refused, switches per masked minute up by 43 to 76 %; the detector's eye points failed too. The eyes are therefore not checked (section 6 states what they show). `mask_ready` keeps a mask with a detection score of at least 0.6, a pose, the smaller eye distance at least 16 px, the five-point error at most 0.4845 and a read turn of at most 45 degrees; it starts one only with a detection score of at least 0.84 (ADR-0004's amendment of 2026-12-08), the pose's eye distance at least 13.5 px, the smaller eye distance at least 17.94 px, the error at most 0.283 and a read turn of at most 38.44. The test cannot be relied on for a misread pose: on wc-tadoma-a's track 1, frames 494 to 524, the nose-tip landmark lay 5.6 to 15.4 px inside the mask while the nose's visible apex was past its edge; whether the detector's nose point is refused there is not measured (those frames are not accepted under 45 / 38.44). What the gate does not see is listed in `gate.rs`'s module doc.

### 5. The camera and the level

The gate's floors are pixels of the 1280x720 output; the capture enlarges a camera with no mode at that size, which lets a small face pass them with no more detail. The pose's assumed field of view is about 1.6 times too short in focal length for the maintainer's webcam, but it is not the cause of the under-turn (the read turn moved 1.0 to 2.2 degrees across the values tried). The constant level is the FIRST form, not the final one: the blind looks preferred it (2026-12-06), reversing the maintainer's wish of 2026-12-05 that the mask follow the light, and on 2026-12-07 they asked again for the brightness to follow the picture, properly done ("6. 마스크 밝기는 영상에서 밝기를 인식해서 되도록 하는 기능은 제대로 구현되었으면 좋긴 해. 관련된 연구가 분명히 있을텐데"). The researched direction is lightness anchoring: a white is judged against the brightest surface near it, so the mask should sit at or a little under that anchor, never far above (glow) nor well under (grey). A later slice keeps today's white as a ceiling and lowers it toward the scene's robust highlight only when it would glow, with a floor; not decided here.

### 6. Costs and limits, as measured

- **The chin.** Counted, not looked at: a face's chin is "uncovered" when ANY of the landmarks 152, 148, 377, 175, 199 is not under `opaque_at` on the product's pose. So counted, it was uncovered on 53 of 78 accepted frames of a labelled set of 96, 104 of 150 of a held-out sample, 69 of 285 of the maintainer's recordings, with the turn bounds of 55 / 48.44. Re-counted under 45 / 38.44: among frames the gate keeps, 46 of 70, 104 of 150 and 58 of 267; among frames masked when a mask must also have started, 38 of 62, 101 of 145 and 55 of 257. Only the one bit per face was kept, so whether only the chin's lower end (152) or more of the chin was uncovered cannot be told from these counts. The 53 of 78 was told to the maintainer on 2026-12-07; the question they answered named only the chin's lower end (section 7 (a)).
- **The eyes.** Not checked. For the mask that ships, with 45 / 38.44, a landmark eye corner (33, 133, 362, 263) lay in a fully covered pixel on 18.09 % of accepted face-frames of the maintainer's recordings, 7.39 % held-out and 1.11 % of the small faces; one of the detector's two eye points on 2.95 / 3.75 / 1.69 %. So the mask's upper edge can cover an eye corner on up to about a fifth of masked frames on some recordings, mostly in ordinary postures and more at a raised chin (on a perspective grid, an inner corner at read pitch +5 to +15 degrees, 16 to 100 px between the eyes). How much of the eye a viewer sees covered is not known from points; it is looked at on sent frames (section 7 (b)).
- **Nose and mouth points.** By settled labels (the per-coordinate median of three blind labels where two disagreed) no labelled point was bare on any accepted frame (held-out 0 of 143; Wilson upper bound 2.6 %; only the bands 80 to 150 px certify). Beside it: by the closed rule's first labels, 1 of 143 (wc-tadoma-a 512); in a sequential look at wc-tadoma-a track 1, frames 500, 502, 503, 508 and 513 bare by both lookers; on the second person, 25 looked frames with the nose's apex past the mask's edge.
- **The far side.** Re-counted on all 22,291 face-frames the gate keeps today (read turn at most 45 degrees): far-side pixels by read turn: 0 to 15 degrees p95 1 px, largest 7; 15 to 30: 3 and 13; 30 to 38.44: 18 and 23; 38.44 to 45: 25 and 335. Frames at 50 px or more: 11, all on one clip (one track, read turn 40.4 to 44.8 degrees, 82 to 335 px), of which 4 are masked when a mask must also have started (82 to 256 px). Under the old bounds of 55 / 48.44 it was 5 of 440 turned frames, with a four-frame flicker of 260 to 367 px on the same clip; those frames are no longer kept.
- **Jitter, no filter.** On seven still segments of the maintainer's recordings (about 10 fps) the mask's nose-bridge anchor moved 0.032 eye distances (p95 per frame) against 0.021 for ADR-0015's artwork centre; its outline 0.021 against the artwork's edge 0.047; mostly in-plane translation. At 30 fps, on two web stretches only: 0.008 and 0.003.
- **The turn bounds' cost.** A mask starts to 38.44 and is kept to 45 read degrees, about 32-35 and 36-41 true degrees on six turntable recordings. Of 785 frames masked between 38 and 55 read degrees under the old bounds on ten recordings, 372 stay masked; 250 of 1,230 frames lookers judged good lose the mask; held-out masked time falls from 663.5 to 653.8 of 820.5 person-seconds; a face past the bound is blurred or the picture stands. The maintainer will judge the blur by trying it ("3. 해보고 판단할게", 2026-12-07).
- **The limit on turned faces** (accepted, section 7 (a)): stated in full in ADR-0004's paragraph "The mask-ready gate's values" and in the sentences entered in section 7 (a). In replays through the whole pipeline at three detector delays with the present bounds no known such frame was shown; but on the first person no mask started at all (masked 0 of 10.4 s), so in practice one person was tested, over two windows of 14.4 s.
- **The nose margin.** On six turntable people (89 frames, 30 to 46 true degrees) the nose's foremost point lay inside the mask on all 85 scored frames; the margin is thin on two of six near 41 degrees (7.5 and 12.5 px) and falls to 3.0 px at 44 to 46.
- **Speed.** On the M1 under load (synthetic mesh, medians): one near face 4.2 ms, two 8.5 ms, a close face 19.4 ms, turned 60 degrees 4.8 ms. The budget criterion proposed is the repository's for the development Mac, a median under a third of a 30 fps period (11.1 ms), measured idle with the real mesh: the close face, under load, is above it. That criterion is a reading of "그냥 m1기준으로 정하자" (2026-12-07), not the maintainer's words.
- **Never measured:** the maintainer's own slow-turn recording; a 30 fps recording of a near face; real small faces beyond two people; the 2018-class laptop.

### 7. The maintainer's word

**(a) Already answered (2026-12-07, to numbered and lettered lists put in Korean).**
- The limit on turned faces: put as "옆으로 돌린 얼굴: 일부 얼굴(작거나 화질이 낮은 경우)에서, 고개를 깊이 돌릴 때 마스크가 코끝을 덮지 못하는 순간이 있을 수 있습니다. 그 화면이 잠시 멈춰서 남을 수 있습니다. 보통은 몇 초이고, "마지막 화면을 멈춰 두기" 설정에서는 최대 60초입니다."; answered "1. 멈춰도 괜찮아 얼마나 있다고". The limit is accepted: the explicit acceptance ADR-0004's paragraph and the roadmap ask for.
- The chin: put as "턱: 마스크가 턱의 아래쪽 끝까지는 덮지 않습니다."; answered "2. 응 알아"; with the invariant sentences below, accepted. The chin counts in section 6 mark a chin uncovered if any of five chin points is; whether more than the lower end shows cannot be told from them; the look at sent frames with the mask that ships will show it, and a wider gap comes back to the maintainer. [2026-12-09: put to the maintainer as "more of the chin showing, 0.25 to 3 %", recommended as a known limit; answered "전부 추천". More of the chin than its lower end showing is a known limit of 0.1.0. (Coordinator, 2026-12-09; wording to be reviewed by the maintainer.)]
- "3. 해보고 판단할게": the blur past the turn bound goes ahead; theirs to revisit. "4. 알았어": a rare cover on a non-face is noted. "5." and "7.": section 1. "6.": section 5.
- Answered "d.그래" (2026-12-07), yes to the four items as they were listed to them: (1) the asset, bundled as a mesh draped over MediaPipe's canonical face, a derived work with the Apache notice; (2) the two invariant sentences as written, which enter with this ADR; their phrase on the eyes is replaced under G's answer (section 7 (b)):
  - `privacy-invariants.md`, `Covered`, the health-mask sentence becomes: *"Under the health-mask style (ADR-0004's amendment of 2026-12-05, approved that day) a found face is covered by its mask (nose and mouth, and the chin down to the mask's lower edge, which may leave the chin's lower end uncovered; the eyes stay visible by design), or by a blur over its region, or the picture stands on a frame in which it was masked or blurred. One limit of this style was accepted by the maintainer on 2026-12-07 ("멈춰도 괜찮아 얼마나 있다고"; ADR-0025): a mask kept on a turned face can leave the nose uncovered. Such a frame is drawn so; it may stand for up to 11 seconds when that face is the only masked one and 1 second beside others, and under the face-lost setting "the last covered frame held still" it can be the frame that is held, for up to 60 seconds. It was found on two people with small camera faces, one of them enlarged 1.5 times by the capture, at read turns of 39 to 44 degrees and once at 28.9; the 25 frames looked at are a lower bound; the turn bound does not bound it, and only one such frame under 38 degrees was looked at; that no mask starts on such a frame was measured on those recordings, not shown in general; ten other recordings with larger faces do not show it absent. It is not on purpose: "show as is" stays the only setting under which a bare face is sent on purpose."*
  - `CLAUDE.md` invariant 1, its second sentence becomes: *"While a face is found it is covered; under the health-mask style that means its mask (nose and mouth, and the chin down to the mask's lower edge, which may leave the chin's lower end uncovered; the eyes stay visible by design), or a blur over its region, or the picture standing on a frame in which it was masked or blurred; a mask kept on a turned face can leave the nose uncovered; such a frame may stand for up to 11 seconds (1 second beside other masked faces) or be held for up to 60 seconds under "the last covered frame held still"; this is not on purpose (a limit the maintainer accepted on 2026-12-07; ADR-0025)."* (The eyes phrase of these two sentences has since been replaced under G, below.)

  (3) the far side with its figures as shown (at most 23 px up to a read turn of 38.44 degrees; 4 masked frames of 82 to 256 px on one clip; section 6): the ellipsoid stands; (4) the smaller edits, which enter with this ADR:
  1. `privacy-invariants.md`, "No recognition, no templates", new item: *"For each masked face a pose (a rotation, a translation and a scale) travels with that frame's plan to the output thread; it is used only to draw its own frame, cleared when the plan is reused or a capture generation ends, overwritten when the plan is next built, and never read for another frame, logged, written or compared (ADR-0025)."*
  2. `licensing.md`, model weights: *"Canonical data from an Apache-2.0 MediaPipe asset that the product needs as constants is kept in Rust source with the upstream header and a change line, as `crates/garim-vision/src/pose/canonical.rs` (ADR-0025); `models/<name>/` is for weights loaded at run time."* And the existing line planning MediaPipe assets for phase 4 becomes: *"Planned for phase 4, each added under the rule below: MediaPipe assets (Face Landmarker, BlazePose, Selfie Segmenter; Apache-2.0, with NOTICE where upstream has one) and RVM (GPL-3.0 code and weights; selected at runtime only when a GPU execution provider exists, CPU uses Selfie Segmenter); MediaPipe's canonical face model is not a model under `models/`: what the product needs of it is Rust constants (`canonical.rs`), and its file is committed unmodified beside the health mask's generated outputs under `assets/covers/health-mask/` (ADR-0025)."*
  3. `CLAUDE.md`, layout, `assets/covers/`, appended: *"; the health mask's maps, generated by Garim's program over MediaPipe's canonical face (derived; Apache-2.0 notice kept), beside that canonical face file, committed unmodified as the generator's input (ADR-0025)"*; that folder's README gains the same statement (entered with the asset's slice; that folder is the UI lane's).
  4. ADR-0015, a note under its status: *"Superseded for the Mask style by ADR-0025 (2026-12-07): the mask is a 3D mesh placed by the head's pose. The emoji covers are unchanged."*
  5. ADR-0004's paragraph "The mask-ready gate's values": "What it leaves, and what is NOT yet approved" becomes "What it leaves, accepted by the maintainer on 2026-12-07 ("멈춰도 괜찮아 얼마나 있다고")", and its last-but-one sentence is replaced by a pointer to this ADR.
- B, the mask's placement and length, first put as: "가. 그대로 공개: 지금의 측정과 평가가 그대로 유효합니다. 얼굴의 비율 하나를 대략 어림할 수 있을지도 모릅니다. 보통의 범위 안인지는 확인하지 못했습니다. / 나. 위쪽 가장자리와 길이를 모두 얼굴 모델의 점에 다시 맞춤: 얼굴의 비율이 들어갈 여지가 없어집니다. 마스크가 4~11mm 길어져서 턱을 더 덮습니다. 측정과 모양의 평가를 다시 합니다."; then, with an overview picture of three variants on the canonical face sent that day, listed as: "B. 마스크의 위치와 길이: 가(지금 그대로) / 나(얼굴 모델에 다시 맞춤, 그림의 가운데 열, 제 권고) / 중간안(위쪽은 지금의 모양, 길이만 다시 맞춤)"; answered "b. 지금으로" (2026-12-07). The answer names the present form. That the placement constants are published as they are is the coordinator's reading, told to them in these words: "마스크는 지금의 모양과 위치 그대로 갑니다. 다시 맞추지 않습니다. 위치의 값도 그대로 공개합니다", with the chin limit and the possible rough estimate of one ratio of their face staying; they raised no objection and answered the next questions ("e. 가", "f. 응"). Because that reading uses the edge of the 2026-12-06 permission, which had excluded a ratio of their face, it was asked on its own on 2026-12-07 (question H): may the two placement constants (the top edge's height, the length to the chin) be published as they are, though read with the statement that the mask was fitted to end at the wearer's chin they may give a rough (about ±5 %) estimate of one ratio of their face, not checked against the ordinary range; answered "응". The placement constants are published as they are. (The maintainer's last answer was two lines, "응" and "가"; they are read as H and then G, in the order the two questions were listed.)
- Answered "c. 해도 됨. 컨펌은 받아" (the three-panel shape modelled by Garim, confirmed before it enters; section 1) and "a. 그정도는 검색을 해" (no ruler measurement from them; published sizes are searched; section 1), both 2026-12-07. That "d" covers exactly the four items above, and the readings of a and c, are the coordinator's reading of those words.
- Answered "e. 가" (2026-12-07), to E as put: ""마스크를 믿을 수 있다"의 확인에서 눈 쪽의 검사를 빼도 됩니까 (승인하신 문장: "코와 입꼬리가 마스크 아래, 눈은 밖에"; 채점: 평범한 자세에서 마스크의 1~18%가 흐림으로 바뀌고 깜빡임)", 가 being: the eye-side check is dropped and only the nose and mouth corners are checked. So the test is section 4's, and this edit enters with this ADR:
  6. ADR-0004's sentence on "Trusted" is replaced in full by (wording to be reviewed by the maintainer; the decision is "e. 가"): *""Trusted" belongs to the mask's own ADR: a mask placed from this frame's landmarks that passes a check against the detector's own points (the gate's values of the paragraph "The mask-ready gate's values" below: the detector's score, a pose, the size floor, the mean distance between the detector's five points and the landmarks' matching points within a bound, and the head's turn within a bound; and the detector's nose and mouth-corner points each in a pixel the mask covers fully; the eyes are not checked, by the maintainer's word of 2026-12-07), on a face the pose could be computed for (ADR-0024: at least 12 pixels between the eye corners)."*
- Answered "f. 응" (2026-12-07), to F as put: may MediaPipe's canonical face model file (Apache-2.0) be committed unmodified, with its copyright notice, as the input the mask's generator needs to remake the mesh. So the file is committed beside the maps (section 1), with its header, the licence text and a `THIRD_PARTY.md` row, and this clause, shown in this ADR, is appended to `licensing.md`'s sentence of (4) 2 above (wording to be reviewed by the maintainer; the decision is "f. 응"): *"; an upstream file that only a generator reads is committed unmodified beside the generator's outputs, with the licence text, not under `models/`"*.
- Recorded, not asked: `garim-render`'s new public items (`MaskShape`, `MaskShape::dental()`, `MaskShape::covers`, `MaskTestPoints`; section 1) are an implementation detail this ADR records because a new `pub` needs an ADR; they are not a question for the maintainer. The same holds for `garim-app`'s product gate, `garim_app::pipeline::MaskReady`, and its constructor `MaskReady::dental()` (added 2026-12-07): the gate composes `garim_vision::mask_ready` with `MaskShape::covers`, and it is public so that the crate's integration tests and the development example `replay_measure` run the gate the product runs and not a copy of it (as that example already builds the product's own detector and landmark factories and `Pipeline`; WebRTC's `rtc_tools/video_replay.cc` builds the real call and receive stream, and FFmpeg's `tools/ffeval.c` calls the library's own expression evaluator, for the same reason). A gate without a shape answers not ready for every face. The hand-off adds these public items, recorded because a new `pub` needs an ADR: in `garim-core`, `Observed::plan_with_poses` (the policy stores each trusted slot's pose in the plan beside its mask region), `CoverPlan::clear_mask_poses` (the loop clears a plan's poses before it is shelved or returned unused), `CoverInput::mask_pose` (a pose is given only for the frame the plan was made for), `CoverInput::blurred_instead_of_mask` and `OutputFrame::blurred_instead_of_mask` (the cover reports a face blurred in place of its mask, for the window's note; refused under any plan but `Covered` or `Holding`), the provided method `Cover::forget_mask_poses` (the loop has the cover forget what it derived from poses whenever a frame leaves the loop neutral: a neutral frame it sends itself, a failed capture, a neutral plan, a refused report, a pair too old, a cover error), and the test-support helpers `set_mask_pose` and `mask_poses`; in `garim-render`, `FrameCover::with_mask`. Section 3's "far to near" is measured without comparing poses: the mask whose face's cover region in the plan has the smaller area is drawn first, the first slot first on equal areas. (Added 2026-12-07 with the hand-off's design; the measure of "far" is Garim's own, because a pose is never compared; a face cut by the frame's edge can be ordered before a farther one, and both stay masked.)

One more sentence is entered for consistency, wording to be reviewed by the maintainer: item 1 of the review checklist in `privacy-invariants.md`, after "a frame that was not drawn covered", gains "(the limit ADR-0025 records for a mask kept on a turned face aside)".

**(b) Answered: G, the eyes (put to the maintainer on 2026-12-07, answered "가" the same day).** The invariant sentences approved on 2026-12-07 ("d.그래") say "the eyes stay visible by design"; for the mask that ships the measurement contradicts it (section 6: an eye corner covered on up to about a fifth of masked frames on some recordings, mostly in ordinary postures, more at a raised chin). G as put to them (a Korean paraphrase; the English sentence below was not shown): the mask's upper edge covers an inner eye corner on 1 to 18 % of masked frames (the detector's eye points on 2 to 4 %), mostly in ordinary postures, more at a raised chin; 가: the limit is accepted, the phrase "the eyes stay visible by design" is replaced by the honest wording, and before the switch the frames the product sent are looked at for an eye covered; 나: the upper edge is lowered. Answered "가": the limit is accepted.
- 가, chosen: the phrase is replaced wherever the rules carry it by "the eyes are left uncovered, though the mask's upper edge can cover the inner corners of the eyes, more often at a raised chin" (wording to be reviewed by the maintainer; the decision is "가"); the switch waits for the look at sent frames under a limit the maintainer sets. The replacement is entered with this ADR at these places, each in full:
  1. `privacy-invariants.md`, `Covered` (the sentence of (a) (2)): its parenthesis becomes *"(nose and mouth, and the chin down to the mask's lower edge, which may leave the chin's lower end uncovered; the eyes are left uncovered, though the mask's upper edge can cover the inner corners of the eyes, more often at a raised chin)"*.
  2. `CLAUDE.md` invariant 1 (the sentence of (a) (2)): the same parenthesis.
  3. ADR-0004, the amendment's Context: "with the eyes visible by design" becomes *"with the eyes left uncovered, though the mask's upper edge can cover the inner corners of the eyes, more often at a raised chin (ADR-0025)"*.
  4. ADR-0004, the amendment's list of rule texts (the line for `CLAUDE.md` invariant 1 and `privacy-invariants.md`, `Covered`): "(nose, mouth and chin; the eyes stay visible by design)" becomes the parenthesis of 1, followed by "(ADR-0025)".
- 나, not taken: the mask's upper edge lowered, a new asset (an explored variant with its top edge 3 mm lower roughly halved the eye-corner refusals, still failing every eyes rule, and gave up about 3 mm of the nose bridge) whose measurement and look would be made again.

G was answered on 2026-12-07 (가): the phrase is replaced as written above; the hold is still not switched on before the look at sent frames for an eye covered by the mask, under a limit the maintainer sets (not yet set). [2026-12-09: put to the maintainer as "a masked face whose eye is partly covered by the mask, 0.5 to 6.5 % by the way of counting", with the recommendation "set no number, a known limit"; answered "전부 추천". No number is set; the share is a known limit of 0.1.0, and the switch no longer waits on it. This also answers "the switch waits ... under a limit the maintainer sets" in (b) above. (Coordinator, 2026-12-09; wording to be reviewed by the maintainer.)]

Asked with this ADR: nothing is left open.

"Accepted" here means: every question this ADR asked is answered; what conditions the switch of the hold is listed below and in the roadmap.

Accepting this ADR does not switch the hold on: the look at frames the product sent, with the mask that ships, comes first, with the roadmap's other conditions. That look includes the eyes, as a gate on the switch-on list: on the frames the product sent with a mask, two lookers mark each masked face whose eye opening the mask covers in part, and the switch waits while that share exceeds a limit the maintainer sets (not yet set); until the limit is set, the switch waits. [2026-12-09: no limit is set, by the maintainer's "전부 추천" to the recommendation "set no number, a known limit" (see the note after G above); the eye share is a known limit of 0.1.0 and the switch no longer waits on it. (Coordinator, 2026-12-09; wording to be reviewed by the maintainer.)]

### 8. Not decided here

The switch of `mask_hold` and the roadmap's remaining conditions (the re-look at sent frames; the bowed and thrown-back clip set); the window's strings for the hold; the three-panel shape (an amendment, confirmed by the maintainer before it enters); the level that follows the picture (section 5); the light's direction; the 63-degree field-of-view assumption; the bench budgets (set when measured idle with the real mesh); a draw error's `Restart` (behaves as `Retry` today).

### Not pursued now (finish first, correct from feedback, 2026-12-07)

- The forward-point variant of the nose-and-mouth test (two more kept frames refused at 39.3 and 42.7 read degrees; its cost unmeasured).
- More profile measurement; the bounds are measured again when a recording of the maintainer turning slowly, near and at two metres, exists.
- The landmark follower's restarts on turned faces (67 of 139 accepted face-frames at 45 degrees and more on the padded clips).

### Consequences

- Good, because only a pose crosses threads, the drawing and the trust test cannot disagree about "opaque", and the asset's source is shipped.
- Bad, because one shape until the amendment; Python remakes the asset; a rigid mask does not follow speech; the level does not yet follow the picture; the costs and the limit of section 6.
- License consequence: a short `LICENSE` notice and `LICENSE-2.0.txt` (the full Apache text) in `assets/covers/health-mask/`, both in `scripts/package_asset_licences.sh`'s required list; two `THIRD_PARTY.md` rows (the derived mesh and maps, "modified by Garim"; the unmodified canonical face file); no NOTICE (upstream has none); `garim-render` takes `sha2` (already in the workspace) as a dev-dependency for the hash tests. No CC BY row: the licence audit found the asset is not Adapted Material of the earlier CC BY 4.0 model (section 1); one history sentence in the asset's `SOURCES.md`.

### Confirmation

The asset's hashes, counts, UV range, and maps with no alpha the draw reads (coverage is geometric); the package script failing without the new `LICENSE`; `license-auditor`. The raster's coverage equal to the point query at zero tolerance; an allocation test; bench rows with budgets. The nose-and-mouth test with the residual kept frames reported by name. The two mandatory failure tests repeated on the drawn mask; `privacy-reviewer` on each slice.

## Pros and Cons of the Options

- **An adapted CC BY model** (pg_4d's "Mask", from a third-party mirror): attribution and provenance through a copy; Garim's own grid matched its outline within 0.9 mm frontal. **Files alone** fail GPL-3.0's preferred form; **a Rust port regenerated in CI** costs more code than the precedents require.
- **A hybrid placement** stretches the mask with the jaw, refused on 2026-12-04; **the 478 points or an outline** across threads puts landmark geometry on the output side.
- **A pose filter**: the best candidate within one frame of lag missed the bar on near faces and raised the nose-and-mouth refusals from 31 to 651.
- **8x, 16x or exact area**: no judged gain; 8x and 16x shrink the opaque set by up to 0.40 and 0.64 % at turned poses. **A contact shadow** drew a wrong line or halo on 8 sheets. **A level following the frame's p90** "reads as a grey mask".

## More Information

Relates to ADR-0004 (the hold, "Trusted", the stand bounds, the gate's values and limit), ADR-0015 (superseded for 마스크), ADR-0017 (enlarging small cameras), ADR-0024 (landmarks, pose). The measurements were made outside the repository from 2026-12-05 to 2026-12-07 and are added to `research_notes/` with the first slice; no picture of a person enters the repository.

## Amendment, 2026-12-13: the three-panel shape

Section 1 said the three-panel shape would follow by its own generator and be recorded here. This amendment is that record for the first slice: the shape exists in `garim-render` as `MaskShape::three_panel()`, one public item beside `dental()`. Nothing in the product chooses it yet; the setting, the gate that follows the chosen shape and the control in the window are later slices with their own gates. (Wording to be reviewed by the maintainer.)

**The asset.** A generated constant table, `crates/garim-render/src/three_panel_mask/mesh.rs` (768 vertices, 1,252 triangles: positions, normals, tangents, triangles; and four ear cords of 48 points), written by `crates/garim-render/tools/three_panel_maskgen.py` from the canonical face's landmark file, the hashes of both and of the four arrays pinned by a test: the form section 1 decided for the dental asset, and nothing new is decided about the form. The shape has no maps of its own and no baked occlusion: it is drawn with flat 2 x 2 maps (a normal-map zero, no fold occlusion, no horizon, an albedo of exactly 1.0) and with the dental shape's head proxy. The renderer did not change. The generator imports nothing of the dental generator; the arithmetic of the functions it needs is copied (twelve for the face's closed skin, and the cord's own), so that this asset does not move when the dental generator changes (`assets/covers/health-mask/SOURCES.md` names them and the revision).

**The ear cords.** The first form of this slice had none, because its generator had never made any and every picture the maintainer had seen had none; asked for the product's pictures, they asked why ("귀끈은 왜 제거해?"), and, shown the mask with cords beside the dental one's, said "응 귀끈 넣음" (2026-12-13). The cords are made as the dental mask's are (the same function, constants and anchors behind the ear), one loop a side as two cords, starting on the middle panel's side edge near its upper and lower corners. One value is this shape's own: a cord starts 0.25 cm behind the cloth, not the dental 0.1: MEASURED: on this flat side cell a start nearer than the drawing's own 0.12 cm margin showed as light dots on the panel at 45 and 90 degrees (0.1 does; 0.25, 0.30 and 0.35 do not). The mesh did not change by a vertex. Measured at fifteen poses: no pixel the mask covers, fully or partly, is drawn differently with the cords; the trust test does not read cords. At yaw 40 and pitch 20 degrees either way no drawn cord pixel comes nearer than 34.9 px to an eye corner or a lower eyelid of the canonical face (drawn from the product's code and looked at; a look, not a rule).

**The method as it was.** This replaces section 1's words "modelled by Garim from patents' published dimensions", which were not what was done (the maintainer accepted the correction on 2026-12-12: "전부 응임", the first of five questions put to them being whether the real method may be written here). The joint was read from two patents, KR 10-0966272 B1 (not in force since 2021) and US 6,123,077 A (expired 2015): each outer panel is welded to the middle panel along its straight edge, an arc and the corners, and the arc is the hinge. US 11,684,096 B2, which section 1 named as a source, was read for its wording only and gives no dimension that is used. The flat pattern has sixteen dimensions: nine are Garim's choice (among them the middle panel's height, 72.5 mm, below the published range), five were read from single published drawings of two makers, one is the mean of five sources, and one follows a patent's words. The worn form was shaped by eye against photographs of such masks worn, by the maintainer's leave for the product (2026-12-12, the same answer), and then draped on MediaPipe's canonical face. The surface is computed on a fine grid and the table keeps a stated subset of its lines, with the two seams sharing vertices: the maintainer found the full grid too dense and chose the coarsest of five samplings shown ("1. v4", 2026-12-13); one row and one column of the middle panel were then put back to remove a light blob that sampling had at each side. No photograph or drawing is in the repository, and no source is named in it.

**What it is not.** It is not a likeness of any maker's product, and it is not described as a respirator or as protective equipment. It carries no mark, text or embossing, and its maps are flat.

**Rights.** What the research of 2026-12-12 found (not legal advice; its note stays outside the repository): registered designs for three-panel masks exist and are in force in Korea and in the United States; that note quotes the two statutes' definitions, which tie a registered design to an article; the European Union's law since 2025-05-01 also reaches non-physical products and files made so that a product can be made; no case was found on a registered design shown in software. What was not done: a search of the Korean and the European design registers. What the maintainer decided, in their words: "디자인 검색할 필요없음. 범용적인 디자인" (2026-12-12).

**Measured (2026-12-13).** Cost at 720p, medians of five quiet rounds on the reference Mac, three-panel against dental in the same rounds: with its cords one face 4.87 against 5.80 ms, two faces 9.90 against 12.08, a close face 20.87 against 27.76 (before the cords: 4.17, 8.24, 18.43 against 5.18, 10.87, 25.72 in that day's earlier rounds); the three rows take the dental budgets (7, 13, 30 ms). On 54 real clips (57,502 face-frames with landmarks; the product's detector, tracker, landmark stage, pose and trust test; nothing of the clips is in the repository), three-panel against dental:

| | three-panel | dental |
| --- | --- | --- |
| the trust test refuses, of face-frames the base gate keeps | 0.29 % | 0.07 % |
| the chin's lowest point under the mask | 82.0 % | 43.2 % |
| all five chin points under the mask | 77.3 % | 38.9 % |
| an eye corner under the mask | 1.15 % | 15.9 % |
| nose margin, 5th / 50th percentile | 12.3 / 63.1 px | 19.7 / 73.8 px |

The maintainer accepted these figures for the full-resolution mesh on 2026-12-12 ("3단마스크 저정도면 충분"); the table's mesh differs from that one's figures by at most a hundredth of each.

**Limits.**

1. At one pose of the 48 counted (the face low and to the left in the frame, turned ten degrees, the mask cut by the frame's bottom edge) seven pixels inside the mask's outline are only partly covered (two or three of their four sub-samples), because the fold between the middle and the upper panel opens there; at the other 47 the count is zero. Two tests pin both (fourteen poses at zero; that pose at exactly seven, none bare). At those pixels the picture behind the mask shows through in part, and the trust test, which looks at the nose tip and the mouth's corners, does not refuse a face for them. The 48 poses are a sample, not a proof about every pose. ACCEPTED by the maintainer as a stated exception for this shape on 2026-12-13, asked by name with the picture of that pose and the choice of closing the fold instead: "예외로 받아들이기". The sentence for `privacy-invariants.md` is entered before, or in the same pull request as, the slice that lets a user choose the shape.
2. The trust test refuses this shape about four times as often as the dental one on the clips scored, more on turned and lowered heads. A refused face is blurred, not bare. [2026-12-21: after the hold's first mask a refused face is left as the frame is. (Entered by the coordinator; wording to be reviewed by the maintainer.)]
3. At the frontal pose the inside of the lower panel shows under the chin (the mesh reaches 4.4 mm below the canonical chin).
4. On the canonical face the profile differs from a worn mask: the face model's nose stands 7 to 12 mm prouder than the photographed wearers'.
5. A real sheet could not quite make the middle panel's bend (a stretch of 7.65 % at one place of the full-resolution surface).
6. It is 112 mm tall on the face against the dental shape's 130.
7. At one pose looked at (the face raised 20 degrees, 36.5 cm, a 1280 x 720 frame) two single pixels on the mask's body, near its lower corners, are drawn 32 and 44 levels darker than their neighbours. Both are fully covered (4 of 4 sub-samples); nothing shows through. Read once, on 2026-12-13, with a temporary probe that was not kept and is pinned by no test: at each of the two pixels the sample that picks the shading (the pixel's centre) took a back face of the lower panel while all four coverage sub-samples hit the middle panel's front, the two surfaces lying within a few hundredths of a centimetre in depth there. So the probable cause is two nearly coincident surfaces, as in limit 1; that link is a reading, not a verified result. Not fixed in this slice; whether other poses show such pixels was not searched.
8. Not measured for this shape, because the sets are gone: this ADR's chin and eye counts on its labelled sets, the looked-good and looked-bare refusals, the turntable nose margin, the turn bounds in true degrees, jitter and speed, whole-pipeline replays, and small faces enlarged by the capture.

## Amendment, 2026-12-13: one shape per frame

With two shapes, the trust test of section 4 and the drawing must read the SAME shape for a frame: a face judged against one outline and drawn with the other could show its nose or mouth. (Wording to be reviewed by the maintainer.)

**The rule.** The render settings name the kind of mask (`MaskKind`: the dental one, the default, or the three-panel one). The inference thread reads the settings once per frame; the kind it read goes to the trust test and travels with the frame's plan to the output, which draws that frame with a cover of THAT kind, whatever the settings say by then. Every other render field (the colour, the style's other switches) is the current one, as before. Nothing in the window or the settings file chooses the kind yet; the product draws and tests the dental one.

**The route, and its precedent.** The question was what a later stage on another thread does with a frame whose setting is no longer its own: draw it with the frame's setting, fall back to a blur, or restart with the neutral frame. OBS Studio applies a filter's update between frames on the one thread that ticks and renders (`libobs/obs-source.c:912-934`, `libobs/obs-video.c:1111-1129`, tag 31.0.0), which Garim's two threads cannot copy. obs-backgroundremoval is the counter-example: after a model change its last computed mask is still drawn on newer frames (`src/background-filter.cpp:236-263`, v1.1.5). GStreamer's `videobalance` holds one value per frame inside one element by a lock (`gstvideobalance.c:521-533`, 1.24.0). MediaPipe shows both routes that hold across stages: a side packet fixed for a graph run, so that a change is a new run (`mediapipe/framework/calculator_base.h:46-55`, at d9471982), or the control travelling as a packet paired with the data packet of the same timestamp (`mediapipe/calculators/core/gate_calculator.cc:46-68`). Garim follows MediaPipe's second route: a restart would show a grey flash for a change of look, a blur would be a visible fault on the user's own click and no project read does it, and the frame carrying its kind shows nothing. Ideas only; nothing is copied.

**What a change of kind does on screen.** Frames already planned are drawn with the kind they were judged under; the first frame of the new kind rebuilds the cover, once per change, as a colour change does. The rebuild drops the kept frame, so a standing picture ends (drawn live, that face blurred) [2026-12-21: after the hold's first mask, that face shown as the frame is; the hold and its first mask survive the change. (Entered by the coordinator; wording to be reviewed by the maintainer.)] and "the last covered frame held still" sends the solid cover until a frame can be kept again. A face the new shape does not cover at its pose is blurred or the picture stands, by section 4's rules. [2026-12-21: or, after the hold's first mask, left as the frame is. (Entered by the coordinator; wording to be reviewed by the maintainer.)] A cover that cannot be built sends the neutral frame.

**Two changes from the plan for the second shape.** That plan had the output blur a face for the frame or two in flight when the shapes differed, and had a change of shape clear the hold's record of which faces were shown masked. Neither is done: the first because drawing with the frame's own kind costs nothing and a blur there is a fault the user would see; the second because the rebuild already drops every frame a picture could stand on, and clearing the record would make each face pass the stricter test for starting a mask again, blurring those between the two thresholds. [2026-12-21: after the hold's first mask, showing them. (Entered by the coordinator; wording to be reviewed by the maintainer.)]

**Public surface.** New: `MaskKind`, `RenderSettings::mask_kind`, `MaskShape::of`, `FrameCover::with_own_mask`, `MaskReady::new`; `MaskGate::readiness` takes the kind; `MaskReady::dental` is gone. A cover whose settings are changed to another kind without a rebuild refuses to draw (the caller sends the neutral frame); the product always rebuilds.

## Amendment, 2026-12-13: the dental mesh is a resampling of the measured one

Section 1 decided "A regular grid of 2,415 vertices and 4,624 triangles". The product's dental mesh is now a SUBSET of that grid: 19 of its 69 rows and 25 of its 35 columns, 475 vertices and 864 triangles, each kept vertex with its position, normal, tangent, map coordinate and occlusion bit for bit; the three maps, the head proxy and the renderer are unchanged. (Wording to be reviewed by the maintainer.)

**Why.** The maintainer found the three-panel mesh too dense and asked whether the dental one could be reduced too ("덴탈도 출일 수 있나", 2026-12-13); shown five variants with pictures and figures they chose the coarsest ("V4, 19%"), and confirmed it after a re-score on real clips ("1. 확정").

**How.** The generator computes the full grid exactly as before (the drape's smoothing and clearances run on that grid) and then keeps the lines named by three constants: the kept rows, the kept columns and one diagonal bit per kept cell. The constants are the stored result of a search made once outside the repository (a greedy removal of the line of smallest two-way cell error down to a target count; always kept: the hem and top-edge rows, the three pleat crease rows, the first, last and centre columns; each cell's diagonal the one of smaller error); the generator runs no search. A test pins the committed arrays to the frozen file of that search by one hash, which is the only proof left in the repository that the mesh is the subset that was measured. Storing the result and not re-running the search follows Godot's importer, which computes its level-of-detail index lists once and stores them (`scene/resources/3d/importer_mesh.cpp`, `generate_lods`, at f2547cfe), and meshoptimizer's workflow of precomputed index buffers (`README.md` at d1118a0a); Blender's Decimate modifier recomputes from stored parameters at every evaluation because it must follow edits upstream (`MOD_decimate.cc` at 19b49268), which does not apply to a fixed asset. Unlike Godot, the search itself is not kept in the repository (one fixed asset, no re-import); `assets/covers/health-mask/SOURCES.md` records its rule.

**What changed in the figures.** Against the earlier mesh: the largest surface distance 0.72 mm (RMS 0.165); the trust test's point query at the front pose differs at 93 of 37,715 pixel centres (21 gained, 72 lost: the outline is slightly smaller, by up to 1.0 px at a yaw of 40 degrees); no pinhole at the poses counted. On 54 real clips (the tool and sets of the amendment above; 52,963 face-frames the base gate keeps), earlier mesh against this one: the trust test refuses 37 against 38; ONE face-frame of 51,225 masked ones changes verdict (masked before, refused now: a yaw of 30 to 38 degrees with the head bowed more than 15), none the other way; switches per masked minute unchanged (6.74); an eye corner or lower lid under the mask 18.26 against 18.37 %; all five chin points under the mask 38.89 against 38.88 % (the lowest chin point 43.19 % both); the nose margin's 5th percentile 0.567 against 0.564 eye distances (on the set `cy` 0.432 against 0.421) and its median 73.7 against 73.8 px. The whole table is quoted in `assets/covers/health-mask/SOURCES.md`. Cost at 720p, medians of five quiet rounds: one face 5.74 → 4.24 ms, two faces 10.9 → 8.90, a close face 26.4 → 23.2; the gate's row 146 → 31.1 µs; the budgets are unchanged. The mask's scratch memory falls from about 2.25 to about 1.1 MB.

**What is visibly different.** At the views' ordinary size, nothing the maintainer or the coordinator could tell (the twelve goldens were looked at beside the earlier ones). Magnified, the pleat ends at the side are polygonal and the chin hem band is slightly thinner at the corners: told to the maintainer before they chose.

**The cords.** Their start points were computed from grid vertices the product's mesh no longer has; they are now computed from the kept surface's side edge and lie 0.25 cm behind the sheet (0.1 before): MEASURED at sixteen poses against the earlier mesh, which itself drew 1 to 11 cord pixels over the cloth at most poses: with 0.25 none is drawn over the cloth and every drawn cord touches the mask, which a test asserts at those sixteen poses. Of the four values tried, 0.25 is the smallest that meets both conditions at every pose: 0.10 drew more cord pixels over the cloth than the earlier mesh at two poses, 0.15 drew one over the cloth at one pose and left a one-pixel gap between a cord and the mask at one, and 0.20 left such a gap at two poses (the figures per value and pose are in `SOURCES.md`). A cord moves by at most 0.164 cm from its earlier line, at its start. At one pose (the head bowed 20 degrees) an upper cord that showed two pixels beside the mask is now hidden. This is the coordinator's decision from the measurement, not a choice the maintainer made: they were told of it on 2026-12-13 with the goldens (the start 0.25 cm behind the sheet, the cords moving by up to 1.64 mm (told to them as 1.65), the two pixels at one pose).

**Measured on the earlier mesh and not again.** Section 4's and section 6's figures from the labelled sets (the refusals among looked-good and looked-bare frames, the held-out points) and the dental column of the amendment above: the labelled sets no longer exist, so those figures describe the 2,415-vertex mesh; the re-score above is what was measured for this one. The licence audit's comparison in section 1 (the mesh's vertices against the 24,800 of the adapted model considered) now reads 475 against 24,800.

## Amendment, 2026-12-18: the second shape is seated higher

Entered by the coordinator; the choices are the maintainer's; wording to
be reviewed by them.

**The request and the choices, in order.** The maintainer (2026-12-17),
with two pictures: "두번째 3면 마스크가 좀 많이 아래로 내려간 것 같은
모양새야. 올려줄 수 있겠어?" The coordinator measured candidates and put
only a lengthened upper panel to them (+0.75 cm), which was built and
then stopped by them: "마스크를 올리라고 했지 마스크를 위로 늘리라고는
안했어" (the coordinator had lengthened the panel without asking). Shown stills of the mask moved as a whole
(+0.50, +0.75, +0.97 cm; ten scenes): "0.97이 나은 것 같아. 근데 윗면이
늘어난 것 같은데 맞아? 늘어나지 않았으면 좋겠는데"; told that at +0.97
the chin's tip shows by about half a centimetre on a frontal face: "응
턱끝이 드러나도 괜찮아". Shown the plain move beside a variant whose
upper panel keeps its length, with the recommendation for the variant:
"전부 추천대로" (2026-12-18). Shown the 54-clip table below, the cords'
loss and the options (go on; raise less; lengthen the lower panel; leave
it): "새 모양으로 진행".

**What changed.** In the generator the seat (`FRONT_Y`, `FRONT_Z`) moves
from (−1.8, 7.9) to (−0.83, 7.92) and the upper panel's pattern height
`UPPER_H` from 5.0 to 4.765; the mesh is regenerated (768 vertices, 1252
triangles, the triangle table unchanged). The plain move alone left the
draped upper panel 0.26 cm longer at the centre (4.475 against 4.212 on
the generator's dense surface: the sheet is draped again at the new
seat); 4.765 brings it back to 4.210. A rigid translation of the earlier
mesh was checked at four depths (0, +0.02, +0.20 and +0.50 cm) and
ruled out: it brings chin and jaw landmarks through the lower panel
at each (16 down to 4), and at +0.50 the chin's own points 152 and 175
still come through while the mask stands 0.77 cm off the nose; the
draped mesh keeps the chin's points behind the cloth or below its
edge. The panel's lean cannot
be restored by a parameter and follows the seat (57.3° to the view axis
against 64.2°).

**The shape on the canonical face (cm; before → after).** Centre top
1.366 → 2.120 (the first shape's 2.337). Lower edge against the chin's
lowest point (landmark 152): 0.443 below → 0.527 ABOVE: the chin's tip
shows; limit 3 (the inside of the lower panel showing under the chin)
no longer holds and is retired. Gaps to the lower eyelids 1.858 / 2.109
/ 2.318 → 1.085 / 1.317 / 1.448; to the inner eye corners 1.695 →
0.939: decision G's sentence on the inner corners holds. Smallest nose
clearance 0.227 → 0.291. Lower panel on the surface 3.621 → 2.855; its
last strip, turned under the chin, stands steeper (on the centre
column it drops 0.73 cm over 1.5 cm of depth, against 2.4 cm before;
read from the two meshes' vertices) and so shows as a rim along the lower edge
in frontal pictures, where it was seen almost edge-on. Height on the
face by limit 6's rule: 110.0 mm. Along +z the lower lip's points (17,
14, 0) and chin points 175 and 199 are behind the mask; 152, 148 and 377
are not. Of the ray check's four directions the landmarks that come
through are 352, 123, 171 and 396; drawn at the frontal pose, 352 and
123 are covered and 171 and 396 lie below the edge, outside the outline.

**On 54 clips (one run, the same frames for all three columns; 17,608
face-frames on which all three shapes pass the gate; F the first shape,
S the second before, K after):**

| | F | S | K |
|---|---|---|---|
| the trust test refuses (of 52,963 base keeps) | 0.07 % | 0.29 % | 0.12 % |
| chin 152 / 148 / 377 uncovered | 56.8 / 58.8 / 52.8 % | 18.0 / 19.2 / 19.1 % | 58.0 / 71.9 / 72.9 % |
| chin 175 uncovered | 25.1 % | 7.8 % | 25.9 % |
| chin 199 uncovered | 6.8 % | 2.2 % | 7.5 % |
| lower lip 17 / 14 uncovered | 0.03 / 0.02 % | 0.02 / 0 % (4 / 0 frames) | 0.05 / 0.02 % (9 / 4 frames) |
| an eye corner (33, 133, 362, 263) under the mask | 15.9 % | 1.15 % | 6.97 % |
| nose margin, 5th / 50th percentile (px) | 19.7 / 73.8 | 12.3 / 63.2 | 14.7 / 72.7 |
| the nose tip uncovered | 0.00 % | 0.01 % | 0.00 % |
| switches per masked minute (an earlier start/keep rule, not the product's hold) | 6.74 | 7.06 | 6.78 |

Against the second shape before, K is worse on chin 175 and 199 in every
subset, on the lower lip, on the eye corners (56.0 % against 13.1 % in
the set of chair-exercise clips, whose faces are small; 52.5 % against
11.7 % with the chin raised) and, by under a tenth of a pixel in three
subsets, on the cord's nearest approach to an eye corner; it is about
the first shape's on the chin, a little above it on the lip and well
under it on the eye corners. The overall figures of the chin, the lip,
the eye corners and the refusals, the cords' loss and the sweep were
shown to the maintainer before "새 모양으로 진행"; the per-subset
figures and the cord's approach were not. The lip frames come from
small faces (23 to 36 px between the eyes): at 1:1 they show chin skin;
enlarged six times, at most a line one pixel wide under the edge. Four
of them are one picture-in-picture inset at the frame's corner, which
the pose model reads about 42° off its axis (the focal length of
section 6's stated limit): with that inset moved to the frame's centre
the same mask is drawn level and fuller, its lower edge about 2 px
lower. The fit of the mask on small faces, long faces and such insets
is deferred to a later version on the maintainer's word of 2026-12-18:
"긴 얼굴, 작은 얼굴은 다음에 개선하는걸로 하자. 마스크 사이징 이슈는
일단 이번 버전에서는 통과".

**Limit 1, restated for this mesh, with the approvals.** Measured at
1280 × 720 with the test camera (a vertical field of view of about 63°)
over a sweep: the head model's origin from 9 to 16 cm from the camera
in steps of 0.5 cm, frontal, and yaw ±10° and ±20° at 10 cm. "10 cm" is
the distance to that origin: the eyes are then about 6.5 cm from the
camera and about 570 px apart, the mask's front about 2 cm from it: a
face that fills far more than the frame. In the sweep: at 10 cm 81 pixels inside the outline
are partly covered, of them 35 bare, as two slivers of about 5 × 14 px
where the side edge meets the upper panel; at 10.5 cm 4 are partly
covered and none bare; elsewhere none. The fold pose of the earlier
limit is closed; a lowered fold pose has one partly covered pixel. The
maintainer, asked alone with the picture of the slivers: "10cm 틈은
받아들일게"; asked alone about the four pixels at 10.5 cm: "응 받아들임"
(both 2026-12-18). Both counts are pinned by a test over the sweep's
nineteen poses. Not measured: a real face at that distance (no sample
clip comes nearer than about twice it); pitch and roll at close range;
other resolutions. The sentence limit 1 owed `privacy-invariants.md`
since the shape became selectable is entered with this change.

**The lower lip on small faces.** On faces of about 23 to 36 px between
the eyes the lower lip's lower points (17, and less often 14) can lie
below the mask's edge: 9 and 4 frames of 17,608 on the 54 clips (the
first shape: about 5 and 4). At the picture's own size the lip is not
seen; enlarged six times it is a line one pixel high. The maintainer
saw such frames enlarged and, asked on 2026-12-18 whether this is
accepted as a limit of the second shape (the question was put beside
two others of other subjects and answered first): "응". Their word on
the mask's fit on small and long faces, "마스크 사이징 이슈는 일단 이번
버전에서는 통과", defers the fit's improvement and is not this approval.

**The cords.** With the chin raised 20° the ear cords show only stubs at
36.5 cm and lie wholly behind the mask at 16 cm (told to the maintainer
on 2026-12-18 with the table); at no pose does a cord change a pixel the
mask covers. Their floors are half this mesh's counts.

**Other limits.** 2: the trust test refuses this shape about 1.7 times
as often as the first (0.12 % against 0.07 %; about four times before).
4 and 8 are unchanged. 5 (the stretch) is not re-measured. 7's kind of
pixel: 84 over the recorded pose list (88 before). The drawing's cost
(Apple M1, five rounds, medians; `BUDGETS.md`): one face 4.36 ms (4.49
with the mesh before), two faces 9.20 (9.49), the close face 21.87
(19.88), each under the first shape's lines of 7, 13 and 30 ms. Not
measured: the look of the panel's lean beyond the pictures the
maintainer saw.

**The tests that tell the shapes apart** use nose points beside the
outer eye, where the first shape's side reaches higher than the
second's ((58, −29) on the 512 × 288 face: at least 8 px inside the
first shape, 7 px outside the second): above the nose the two top edges
are now 0.22 cm apart and no point tells them apart by 5 px. No real
face has its nose there; the tests prove which shape the gate judged.

**Hard calls.** The seat, the kept length, the chin's tip and the
slivers are the maintainer's choices from pictures and figures, quoted
above; no outside precedent is claimed for them. The geometry guards'
bounds follow the repository's rule (three quarters of the measured
gap); the cords' floors follow the cord tests' own rule (half the count
drawn), and the sweep's counts are pinned exactly.

## Amendment, 2026-12-19: the mask is lit by the scene's light

**What was wrong.** Item 8's light was one direction fixed in camera
space, slightly from the picture's right. Measured on 76 clips and four
of the maintainer's recordings (scratch; no picture of a person is in
the repository): (1) the mask leaned by where the face sits in the
frame: on faces looking at the camera its left-minus-right brightness
fell by 0.42 luma per degree of the face's horizontal offset; (2) on
large faces with a clear side light the mask's brighter side was
opposite to the face's in 68 % of frames. The maintainer asked for the
direction to be handled and set the aim (2026-12-19): the mask must not
look foreign on the face; an exact match is not needed; the light
belongs to the scene: "보통 빛은 사람얼굴 방향이 바뀐다고 실시간으로
바뀌지 않아 … 얼굴을 옆으로 돌린다거나 하면 마지막 상태를 유지한다거나
해도 충분히 자연스러울거라 생각해 … 느리게 자연스럽게 반영해도 충분히
자연스럽고 복잡하지 않을 것이라 봐"; the choice of method was delegated
to the coordinator that day, to be reported with pictures.

**Decision (replaces item 8's fixed direction; item 2 gains one value).**

1. *The viewing-ray frame.* Each mask's light is turned by the shortest
   rotation that takes the camera's axis onto the ray to that face (the
   pose's translation), so a face looking at the camera is lit the same
   wherever it sits. After the turn the light's up part is kept at the
   drawing's floor exactly (set to the floor, the other two parts scaled
   to unit length; the emulation follows).
2. *The scene's light.* One value per capture generation, the light's
   sideways part x (the light is `[x, y, y]` of unit length). Per frame
   every face given landmarks, masked or blurred, within 35° of the ray
   to it, contributes `clamp(0.38205·u, ±0.25)`, u being the sideways
   coefficient of a least-squares fit of skin luminance on the posed
   normals of 63 skin landmarks (a ridge of 0.01 per sample; samples
   whose normal's z is under 0.4, whose 3 × 3 patch leaves the frame or
   whose centre pixel is near black are skipped; at least 12) over the
   mean luminance. A frame's contributions are averaged; a contributing
   frame counts the time since the last contributing frame, at most
   0.1 s; the value is the time-weighted mean of the contributions
   until 7.96 s are gathered, then a first-order low-pass at 0.02 Hz;
   held on every other frame; 0 before the first contribution.
3. *What crosses to the drawing (item 2).* Beside each mask's pose the
   plan carries that one value; a late plan gives none.
4. *What is kept.* The value and its averaging state, in the cover
   policy; cleared on a new capture generation and whenever the policy
   is made anew; held through a model error, a capture timeout and the
   style being off (`privacy-invariants.md`, "No recognition, no
   templates"). The development example that replays clips prints the
   value; the product logs and writes nothing of it.
   The maintainer approved this kept state on 2026-12-20, shown the
   sentence in plain words with the measured costs: "응".

Public items this adds: `garim_core::SRGB_TO_LINEAR` (the sRGB decode
table moves from `garim-render` to `garim-core`, the one place both the
drawing and the estimate can reach), `garim_core::LightSample`,
`garim_core::MASK_LIGHT_X_MAX`, `Observed::feed_light`,
`CoverInput::mask_light`, `garim_vision::skin_slope`. No dependency and
no model is added; the table of 63 sample normals is derived from the
canonical face model already listed in `THIRD_PARTY.md`.

**Measured (a measuring build of this rule drawn over the 76 clips and
four recordings; 76,377 masked frames).** Large faces with a clear side
light: the mask's brighter side agrees with the face's in 87 % of
frames (the fixed light: 31 %), opposite in 4 % (68 %), opposite by 10
luma or more in 0 % (63 %). The value inside 397 head turns changes by
0.0014 at the median and 0.017 at the 90th percentile (the largest
0.208, in a clip's first two seconds).

**Measured again on the product's code (the replay example of this
change, 76 clips and the four recordings; the first mask shape only: the
second shape's light was checked on its snapshots, not on clips).** The
product's value equals the measuring build's (the difference at the 90th
percentile: 0.0018), and its sent frames equal that build's drawing
inside the mask (at most one pixel differing by more than 2 on a frame).
Agreement on large side-lit faces 87.6 %. Changes of the mask's brighter
side per minute at the 90th percentile: 3.5 outside ±5 luma, 0 outside
±8 (the fixed light: 0 and 0). In no clip was a mask already drawn when
the first contribution set the value. The mask's top-minus-bottom
brightness does not follow the face's vertical offset (0.05 luma per
degree, r 0.08); the light's floor can act on about 2 % of masked frames
(a face more than 24.5° above the axis).

**Costs and limits, as measured.**

1. The mask is slightly less steady: its left-minus-right range within
   two seconds is 8.9 luma at the median and 17.6 at the 90th percentile
   (the fixed light: 7.5 and 15.5). Changes of the mask's brighter side
   per minute, counted outside a band of ±5 luma: 4.0 at the 90th
   percentile (the fixed light: 0); outside ±8: equal.
2. In twelve of the 76 clips the mask lies further from the face's
   brighter side than under the fixed light by 3 luma or more; in six of
   them it ends against the face by 2 to 7 luma (several with two people
   or mirrors). Where the fixed light happened to be on the face's side
   the new light is weaker.
3. One value serves the whole scene: in 12 of 15 clips with two
   contributing faces their own values differ in sign or by more than
   0.15; the mask of one of them is then lit for the other.
4. On evenly lit faces that are turned the agreement falls (46 % to
   31 %) while "opposite" falls too (47 % to 41 %).
5. The first contribution sets the value at once (a step from 0); the
   first seconds are a running mean (the 90th percentile of the distance
   from the settled value: 0.19 at 2 s, 0.12 at 5 s).
6. The turn into the viewing-ray frame uses the assumed field of view of
   item 5; over the clips it over-corrects by 0.12 luma per degree. The
   vertical lean was measured on the product's code (above).
7. After a long absence within one capture generation the old value is
   kept and followed slowly; not measured over hours.
8. The mask's level and colour against the scene are not handled here
   and are the larger remaining cue (the next change).

**Hard calls and precedent.**

- *Smoothing a light estimated from a face.* mtr-facemesh 7.10.0 (ISC;
  the npm package's bundle `dist/lib/mtr_facemesh.js`, around line
  11731: `dirMinCutoff:.1,dirBeta:.05`) filters its image-plane
  direction with One-Euro filters at 0.1 Hz and re-estimates every third
  frame; ARKit (`ARDirectionalLightEstimate`) and ARCore
  (`LightEstimate`) hand out a per-frame estimate and document no
  filter. Garim's fixed 0.02 Hz is slower than the one precedent that
  smooths; it rests on the maintainer's direction above and on the look
  of the clips.
- *The frame of the light.* ARCore's Augmented Faces sample lights in
  the face's frame (`AugmentedFaceRenderer.java`, google-ar/arcore-android-sdk
  at a56a896d), ARKit and ARCore's world tracking in world space,
  jeelizFaceFilter's demos in camera space (6f269512), MediaPipe's
  effect renderer not at all (`effect_renderer.cc`, e9957c0b). No
  precedent was found for a light defined by the view ray to the face
  (searched: "face filter overlay lighting relative to view ray
  perspective off-axis face shading compensation AR"; the renderers
  above); it rests on Garim's measurement of the lean.
- *The 35° gate and the ±0.25 clamp.* No precedent found (searched the
  light and skin estimates of face3d, eos, pyVHR, DECA's data code and
  MediaPipe's face stylizer for a yaw or pitch gate; the same and
  mtr-facemesh for a limit on the direction: they gate by per-point
  visibility, and mtr-facemesh fades to frontal by a confidence). Both
  are from Garim's measurement and look; the gate was widened from 15°
  on the maintainer's word that it should update wherever enough of the
  face can be measured.
- *A long time step.* Bevy caps a clock's step at 250 ms
  (`crates/bevy_time/src/virt.rs`, 4795b43d: "it is better to lose the
  extra time") and Godot at eight physics steps a frame
  (`main/main.cpp`, 1c20993e); MediaPipe's and the reference One-Euro
  filters pass any forward gap through; Garim's landmark follower
  clears its state after a gap. The scene's light follows the clocks:
  time in which no face was measured is not evidence about the light,
  and the last value is kept.
- *The fit.* Least squares of radiance on the normals, as face3d's
  `fit_light` and scalismo-faces do with spherical harmonics; first-order
  terms only; nothing copied. The sample set (cheeks, forehead, nose
  bridge; no eye, brow, lip or nostril point) is Garim's own; pyVHR's
  skin regions on the same landmarks are the nearest practice.
