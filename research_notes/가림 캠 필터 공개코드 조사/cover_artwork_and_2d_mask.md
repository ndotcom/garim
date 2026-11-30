# A3 render research: artwork sources, a 2D mask from five points, cover strength

Research for the A3 ADR (`docs/roadmap.md` lines 179-183). Read-only; nothing in the
repository was changed. Gathered 2026-11-30.

How to read the tags:
- **[source]**: read in the file at the pinned commit (the line numbers are from that commit).
- **[licence]**: read in the licence file itself.
- **[vendor]**: vendor or FSF/CC documentation page.
- **[abstract]**: the paper's abstract (OpenAlex/arXiv metadata). The full text was read only where stated.
- **[README]**: the project's README or FAQ, not its code.
- **[inference]**: my reasoning. It is not a fact from a source.

Pinned commits (HEAD of the default branch on 2026-11-30, `gh api repos/<r>/commits`):

| Repo | Commit |
| --- | --- |
| googlefonts/noto-emoji | `99701e07d3d1fe1bdbcdb14964547f0fd592966f` |
| jdecked/twemoji | `b6b55fef1e8636b540a6d016a4729ca8cdf2e60b` |
| hfg-gmuend/openmoji | `2038866215b0d8217cc3f62e595ddef88edf9656` |
| microsoft/fluentui-emoji | `1ffb34c752ecf5d402f04cfb4b392c77f57c54bc` |
| toss/tossface | `37720aa5cf2ec9a853a9787f29e39002c58cc2e7` |
| mozilla/fxemoji | `270af343bee346d8221f87806d2b1eee0438431a` |
| C1710/blobmoji | `7dd14d2b0141693485fd26bc35817bd290352a79` |
| webcamoid/webcamoid | tag 9.4.0 = `b6e2c6505054fec208582ff5b236e29efa5e2c24` (FaceDetect was removed from `master` later; see Q1b) |
| stream-labs/facemask-plugin | `ac4808aae14ccaa05c6b2c3971db898a06444ddc` |
| jeeliz/jeelizFaceFilter | `6f2695120b992511fd6cb1fd80c600bb957cd08c` |
| alievk/avatarify-python | `862182cfbca5bd8a7473bed9c5f69f92e8d5cc7b` |
| jitsi/jitsi-meet | `f6e06d3a325e94035a618c3799b7e80ddfeff913` |
| bigbluebutton/bigbluebutton | `b3a6500b70d5424aa19c9adb342ed0b97ea5b11d` |
| opencv/opencv (5.x) | `9778f73011865dd55e3abd123d3f0edd03952cac` |
| deepinsight/insightface | `c6c3af7bd2d0a0bf4b78c78437357f3521aa5d52` |
| davisking/dlib | `a7b38a1f12fda2e99f207d501ff9c8a5d040b90f` |
| google-ai-edge/mediapipe | `2f787dbfe2cb65152d3be409aaff8484a4e8f21b` |
| casiez/OneEuroFilter | `3e2b68b692be3465444057698819ac258ddcdc71` |
| ORB-HD/deface | `09b670db307b970cff6fad1848cf04d5f0810ec4` |
| r3dg0d/blurcam | `953e72f202f7048d9a8c4927496666e016114fa7` |
| occ-ai/obs-detect (archived) | `a4f4928e26b915ceaf0fc2d545d284ca1ea4bbfa` |
| signalapp/Signal-Android | `2dd57038758b7630c028dcfd5eaf4e27acc0b11a` |

Note on the brief: the cover modes in `docs/ui-spec.md` section 4 are 마스크, 얼굴 전체,
모자이크 and 이모지. There is no per-face blur mode. "Blur" appears only as the default
`FaceNotFound` whole-frame output (ADR-0004 lines 54-59, ui-spec section 9) and as a
background effect. So Q3 covers both: per-face mosaic, and the whole-frame "strong blur".

---

## Q1a. Emoji artwork

### FSF and CC statements that apply to all the sets

- **Apache-2.0** is "compatible with version 3 of the GNU GPL" **[vendor]**
  ([FSF licence list, #apache2](https://www.gnu.org/licenses/license-list.html#apache2)).
- **Expat (MIT)** is "compatible with the GNU GPL" **[vendor]** (same page, #Expat).
- **CC BY 4.0** "is compatible with all versions of the GNU GPL; however, like all CC
  licenses, it should not be used on software" **[vendor]** (same page, #ccby).
- **CC BY-SA 4.0** "is one-way compatible with the GNU GPL version 3", but "you can not
  license your adapted CC BY-SA works under the terms of 'GNU GPL version 3, or (at your
  option) any later version'" unless you name Creative Commons as the §14 proxy **[vendor]**
  (same page, #ccbysa). Creative Commons agrees: GPLv3 was declared BY-SA-compatible on
  2015-10-08, one-way only **[vendor]**
  ([CC compatible licenses](https://creativecommons.org/share-your-work/licensing-considerations/compatible-licenses/)).
- **OFL-1.1** is "a free copyleft license for fonts", and its only unusual requirement
  (when sold, the font must be bundled with software) "is harmless" **[vendor]**
  (FSF #SILOFL). Garim already ships an OFL font unmodified next to the GPL program (ADR-0005).
- **CC0** "Both public domain works and the lax license provided by CC0 are compatible
  with the GNU GPL" **[vendor]** (FSF #CC0).

### The sets

| Set | Artwork licence (file:lines) | Fonts vs images | Attribution | GPL-3.0-or-later bundling | Formats | Modified versions |
| --- | --- | --- | --- | --- | --- | --- |
| **Noto Emoji** | `2D/svg/LICENSE` 1-3: "Copyright 2013 Google, Inc. … Licensed under the Apache License, Version 2.0" **[licence]**. `README.md` 28-34: fonts under OFL 1.1, "Tools and most image resources are under the Apache license" **[README]** | `2D/fonts/LICENSE` and `3D/fonts/LICENSE` are OFL 1.1 **[licence]**. **Discrepancy:** the README points "Apache" at `./LICENSE`, but the root `LICENSE` became OFL in commit `254596e5f8a7` ("Update LICENSE to OFL", 2024-07-29) **[source]**. `2D/png/` and `3D/png/` have no LICENSE file of their own (tree listing) | Apache §4: keep the notice and ship the licence text. No NOTICE file was found in the repo tree | Yes for `2D/svg` (Apache-2.0 → GPLv3, FSF). The PNGs and the 3D set are ambiguous because the README and the root LICENSE disagree. Prefer the SVGs and rasterise them yourself | SVG (`2D/svg/emoji_u1f637.svg` exists), PNG at 32/72/128/512, COLRv1/CBDT fonts, 3D PNG + fonts | Apache-2.0 allows them (§4b: state the changes). Blobmoji is an example: a modified fork that carries the same licences with a modification notice (`C1710/blobmoji` `README.md` 44-55) **[README]** |
| **Twemoji** (jdecked fork) | `LICENSE-GRAPHICS`: CC BY 4.0 full text **[licence]**. `README.md` 269-275: "Code licensed under the MIT License … Graphics licensed under CC-BY 4.0" **[README]** | No font in this repo (`assets/72x72`, `assets/svg`) | CC BY: credit, a link to the licence, and a note of changes. The project says a mention in "the 'About' section" is enough (`README.md` 223-227) **[README]** | Yes: the FSF says CC BY 4.0 is compatible with all GPL versions. Fits Garim's About screen (ui-spec 7.1) | SVG, 72×72 PNG | Yes (CC BY adapt right). State the changes |
| **OpenMoji** | `LICENSE.txt`: CC BY-SA 4.0 **[licence]**. `README.md` 80-85: graphics CC BY-SA 4.0, code LGPL-3.0 **[README]** | `font/` is under the same CC BY-SA (README 63-71 footnote ¹) **[README]** | Credit line suggested in `README.md` 55-60, and changes must be noted (`FAQ.md` 18) **[README]** | **Only as an unmodified, separate work** (aggregation). A modified emoji built into the program cannot be put under "GPLv3 or later" without naming CC as the §14 proxy (FSF #ccbysa). The existing report already advises avoiding it (`reports/가림 캠 필터 공개코드 조사.md` line 62) | SVG, PNG (`color/`, `black/`), fonts | Yes, but ShareAlike: adaptations must be CC BY-SA 4.0 (`FAQ.md` 19) **[README]** |
| **Fluent Emoji** (Microsoft) | `LICENSE` 1-3: "MIT License … Copyright (c) Microsoft Corporation." **[licence]**. The README has no separate artwork licence statement **[README]** | No font. Each emoji has `3D/*.png`, `Color/*.svg`, `Flat/*.svg`, `High Contrast/*.svg` (`assets/Face with medical mask/` tree) **[source]** | MIT: keep the copyright and permission notice | Yes (Expat → GPL, FSF) | SVG (three styles), 3D PNG | Yes (MIT). **Inference:** the MIT text speaks of "software", and the FSF advises against software licences for art. A reviewer may still want the MIT notice shipped next to the files |
| **Mozilla FxEmoji** | `LICENSE.md`: code Apache-2.0, "License for the Visual Design: CC BY 4.0" **[licence]** | n/a | CC BY | Yes | SVG | Yes. **Not maintained:** last push 2024-03-10 (`gh api`) |
| **Tossface** (Korean) | `LICENSE` 15-16: free use and redistribution unless one sells it by itself, uses it "부정한 목적" (for an improper purpose) or makes "허용되지 않은 수정본" (modified versions not permitted); bundling allowed for the **original** only, with the notice **[licence]** | n/a | Keep "토스페이스 저작권 안내" and the licence text | **No.** The ban on unauthorised modification and the vague purpose clause are restrictions that the GPL's "no further restrictions" rule and the free-software definition do not allow (**inference**; the FSF list has no entry for it) | font/SVG under `dist/` (not examined further) | Not allowed without permission |

Others searched but not used: Blobmoji (`C1710/blobmoji`, Apache/OFL like Noto, **archived**,
last push 2024-03-06); Mutant Standard, JoyPixels/EmojiOne (not examined; not free
licences per their websites, so treat as **unverified**).

### Q1b. Mask artwork in comparable projects

| Project | What it ships | Licence of the artwork (verified) | Usable? |
| --- | --- | --- | --- |
| **Webcamoid** FaceDetect (GPL-3.0-or-later code, `facedetectelement.cpp` header) | 2D PNG masks drawn over the Haar face box: `angel.png`, `bear.png`, `cat.png`, … in `libAvKys/Plugins/FaceDetect/share/masks/` (tag 9.4.0) | `share/masks/README.txt` line 1: "All files in THIS FOLDER incorporates work from https://openclipart.org/", followed by the full CC0 1.0 text **[licence]**. The CC0 status of each picture on openclipart was **not** checked | CC0 → GPL-compatible (FSF). A real precedent: the same licence as Garim and a 2D mask set. On `master` the plugin was ported to OpenGL (`55d172469f93`, 2026-07-10) and is no longer in the tree, so pin tag 9.4.0 |
| **Streamlabs facemask-plugin** (repo `LICENSE` = GPL-2.0) | 3D masks as JSON + FBX imports (`data_ext/masks/*.json`) | Each mask JSON line 9: `"license": "Copyright 2017 - General Workings Inc. - All rights reserved."` **[source]** | **No.** The code is GPL-2.0, but the artwork is all-rights-reserved |
| **Jeeliz FaceFilter** (`LICENSE` Apache-2.0) | three.js demos with masks (`demos/threejs/anonymous/dev/anonymous_mask.blend`, `casa_de_papel_mask.blend`, …) | `README.md` 89: the demos "are released under the FaceFilter licence" (Apache 2.0, README 740-742) **[README]** | Licence: yes. **Inference:** the "anonymous" (Guy Fawkes) and Casa de Papel masks copy third-party designs, and "anonymous" collides with invariant 1's wording. Not a fit |
| **avatarify-python** | Face reenactment (First Order Motion Model), no mask art | `LICENSE.md`: CC BY-NC 4.0 **[licence]** | **No** (non-commercial) |
| **Jitsi Meet** / **BigBlueButton** | Backgrounds only, no masks: `images/virtual-background/background-1..7.jpg`; `bigbluebutton-html5/public/resources/images/virtual-backgrounds/*.jpg` | No per-image licence or credits file in either tree (grep of the tree listings for licen/readme/credit under those folders) **[source]**. The repo licences are Apache-2.0 / LGPL-3.0 (GitHub metadata) | Not a source of masks. The images' provenance is unrecorded, so they are not usable either |
| **obs-detect** (GPL-2.0, archived) | Blur, pixelate, solid colour; no artwork | n/a | n/a |
| Sketchfab/3D | The existing report found 0 CC0 surgical/KF94 meshes (`reports/…조사.md` lines 62, 371) | (repo report) | Make our own |

**Own drawings: how the repository records them.** `assets/backgrounds/README.md` says
the drawn scenes "were drawn for Garim and are part of the project, under its licence
(GPL-3.0-or-later); they do not come from a third party". It keeps a table of file → UI
name, and states that the `.svg` is the source and the `.png` is rendered from it ("Edit
the SVG and re-render the PNG; do not edit the PNG by hand"). Third-party CC0 photos have
`photos/SOURCES.md` with the URL, author, licence and SHA-1 of the original **[source]**.
A drawn mask set can copy the first pattern (SVG source = the GPL "preferred form for
modification"). A third-party emoji set copies the second, plus its licence file.

---

## Q2. A 2D mask from YuNet's five points

**What YuNet gives.** A 15-column row: bbox x, y, w, h; right eye (4-5), left eye (6-7),
nose tip (8-9), right mouth corner (10-11), left mouth corner (12-13), score (14)
(`opencv modules/objdetect/include/opencv2/objdetect/face.hpp` lines 61-69) **[source]**.

### Placement: similarity transform from the five points

1. **OpenCV `FaceRecognizerSF::alignCrop`** (`modules/objdetect/src/face_recognize.cpp`
   lines 42-55, 79-~175; Apache-2.0) reads exactly YuNet's columns 4-13. It fits a
   least-squares **similarity** transform (Umeyama: demean, SVD, reflection check on
   `det_u*det_vt`) to a fixed five-point template
   `{38.29,51.70},{73.53,51.50},{56.03,71.74},{41.55,92.37},{70.73,92.20}` in a 112×112
   frame, then `warpAffine` **[source]**. Garim would use only the geometry: run the same
   fit in reverse to map a mask template authored in "template space" onto the frame. The
   recognition part of that class is out of bounds (invariant 2).
2. **InsightFace `estimate_norm`** (`python-package/insightface/utils/face_align.py`
   lines 6-25; the code is MIT per `README.md` line 40, the models are non-commercial per
   lines 42-44) uses the same `arcface_dst` template and
   `skimage.transform.SimilarityTransform().estimate` **[source]**. This is the second,
   independent use of one template with a 4-DOF similarity fit.
3. **dlib `get_face_chip_details`** (`dlib/image_transforms/interpolation.h` lines
   2062-2110, BSL-1.0) does the same from its own five-point model (four eye corners and
   the nose base, a different point set) with `padding` 0.2 and `find_similarity_transform`
   **[source]**.
4. **MediaPipe face-detection ROI** (`mediapipe/modules/face_landmark/face_detection_front_detection_to_roi.pbtxt`
   lines 16-46, Apache-2.0) takes **roll** from the eye-to-eye vector (keypoints 0 → 1,
   target angle 0°), and **scale** from the detection box, ×1.5 and squared on its long
   side (`scale_x: 1.5`, `scale_y: 1.5`, `square_long: true`) **[source]**.
5. **Webcamoid FaceDetect** (`facedetectelement.cpp` lines 347-362) draws the mask image
   into the axis-aligned, scaled face rect. There is no rotation and no landmarks
   **[source]**. This is the baseline that 얼굴 전체 already gives.

**Roll** is solved by all of 1-4: a similarity transform carries the rotation.

**Scale:** two precedents. Template fit (1-3): scale follows the inter-ocular and
eye-to-mouth distances. Box-based (4, and deface's `scale_bb`, see Q3): scale follows the
detector box.

**Yaw (profile, one eye hidden).** No source was found that handles it from five points.
Searches tried: GitHub code for YuNet/RetinaFace five-point yaw; a web search for "estimate
head yaw from five facial landmarks nose tip offset eye midpoint YuNet RetinaFace". The
results were only CNN pose papers (arXiv 1812.00739) and an unverified crate. **Inference:**
under yaw the eye distance shrinks, so a pure template fit shrinks the mask while the face
box does not. MediaPipe's choice of the box for scale (4) is the precedent for taking scale
and coverage extent from the box, and only rotation (and perhaps the nose offset) from the
points. This keeps the cover at least as large as the box that 얼굴 전체 covers.

**Jitter: One Euro filter.**
- Paper: Casiez, Roussel, Vogel, "1 € filter: a simple speed-based low-pass filter for
  noisy input in interactive systems", CHI 2012, DOI 10.1145/2207676.2208639 **[abstract
  metadata, OpenAlex]**.
- Reference implementation: `casiez/OneEuroFilter`, BSD-3-Clause
  (`python/LICENSE`, `cpp/OneEuroFilter.cpp` line 11), including a Rust crate
  (`rust/Cargo.toml`: `license = "BSD-3-Clause"`) **[licence]**.
- MediaPipe's C++ version (`mediapipe/util/filtering/one_euro_filter.cc` lines 95-123,
  Apache-2.0): `cutoff = min_cutoff + beta*|dx|`, `alpha = 1/(1 + tau/te)`,
  `tau = 1/(2π·cutoff)`, with timestamps passed in **[source]**. This matches Garim's
  "time comes in as a parameter" rule.
- MediaPipe scales the velocity by **1 / object size** (the mean of the bbox width and
  height), so that the filter acts the same near and far
  (`calculators/util/landmarks_smoothing_calculator_utils.cc` lines 44-67, 121-129)
  **[source]**.
- The tuning procedure is in the existing report (`reports/…조사.md` line 102).
- **Inference:** filter the transform parameters (centre, log-scale, angle), not the
  matrix entries, for the reason the report gives about Needle FaceFilter.

---

## Q3. What "covered" means for mosaic and blur

### Research (none of it claims a safe threshold)

- **Bachmann 1991** (Eur. J. Cognitive Psychology 3(1):87-103, DOI 10.1080/09541449108406221):
  identification was worse at "15 pixels per face in the horizontal dimension" than at any
  finer level, with an abrupt drop going from ≥18 to 15 px/face **[abstract]**. Faces were
  still identified at 15.
- **Costen, Parker, Craw 1994** (Perception 23, DOI 10.1068/p230129): tested 9-45
  px/face. "Removal of a critical range of at least 8-16 cycles per face" explains the
  step decline. Quantisation (mosaic) impairs more than Fourier low-pass or Gaussian blur
  of equal frequency content **[abstract]**.
- **Bindemann et al. 2013** (Appl. Cognitive Psychology, DOI 10.1002/acp.2970):
  unfamiliar-face matching "was close to chance with a horizontal image resolution of only
  8 pixels per face" **[abstract]**.
- **Lander, Bruce, Hill 2001** (Appl. Cognitive Psychology 15(1):101-116): with famous
  faces, pixelated or blurred, "participants were still able to recognize some", and
  "moving images of faces were recognized better than static ones" **[abstract]**. This
  is relevant because Garim sends video.
- **Demanet et al. 2007** (Psychologica Belgica 47(4), DOI 10.5334/pb-47-4-261): non-face
  cues (hair, clothes) compensate, and "masking was never a hundred percent effective".
  Enlarging the masked area lowers recognition **[abstract]**.
- **2017 Perception study** (DOI 10.1177/0301006617710621): the highest pixelation level
  "did not fully eliminate face recognition" **[abstract]**.
- **McPherson, Shokri, Shmatikov 2016**, "Defeating Image Obfuscation with Deep Learning"
  (arXiv 1609.00408, **full text read**). This is closed-set identification by a network
  trained on obfuscated images (pp. 3-4: the adversary "needs the set of possible faces").
  - AT&T faces (92×112) at 16×16 mosaic windows, i.e. about 6×7 blocks per face: top-1
    96.25 % vs 2.5 % chance (Table 2).
  - FaceScrub at 16×16: 57.56 % vs 0.19 % chance.
  - YouTube face blur: AT&T top-1 57.75 % (Table 3).
- **PULSE** (Menon et al., arXiv 2003.03808) calls its upsampling of low-resolution faces
  "face hallucination": the output downscales correctly; it is not a recovered identity
  **[abstract]**.

### What tools ship (all fixed in pixels, none relative to face size except deface's blur)

| Tool | Mosaic | Blur | Box growth | Source |
| --- | --- | --- | --- | --- |
| deface (MIT) | `--mosaicsize` default **20 px**, colour taken from each block's top-left pixel | `cv2.blur` with kernel **= box / 2** (`bf = 2`: "number of pixels in each dimension that the face will be reduced to"), inside an ellipse | `--mask-scale 1.3`; `scale_bb` adds `0.3·w` on **each** side, so the box is actually 1.6× wide | `deface/deface.py` lines 21-28, 42-67, 297-307 **[source]** |
| blurcam (MIT) | `pixel_size` 20 by default; preset `privacy` = **36 px** + padding 0.4 + fail-safe; INTER_AREA down, NEAREST up | Gaussian kernel 45 px | `max-privacy` = opaque censor, padding 0.5 | `include/blurcam/config.hpp` 13-15, `src/config.cpp` 89-99, `src/effects.cpp` 51-71 **[source]**; README 10-11: "Blur and pixelation do not guarantee anonymity" **[README]** |
| Webcamoid FaceDetect (GPL-3) | grid **32×32 px** | blur radius **32 px** | user scale | `facedetectelement.cpp` 66, 92, 363-377 **[source]** |
| obs-detect (GPL-2, archived) | slider 1-30, default 0 | Kawase blur, same slider | n/a | `src/detect-filter.cpp` 195-196, 442, 1105-1116 **[source]** |
| Signal-Android image editor (AGPL; read only) | n/a | Downscales the **whole image** to ≤300 px on its long side (after a ≤2048 px preview), RenderScript Gaussian at `STRONG_BLUR = 25` (the API maximum), then masks it onto the face rect | n/a | `lib/image-editor/.../UriGlideRenderer.java` 54-58, 78, 261-276 **[source]**; "Supported range 0 < radius <= 25" ([Android docs](https://developer.android.com/reference/android/renderscript/ScriptIntrinsicBlur)) **[vendor]**; the blog post says detection does not "detect every face 100% of the time" ([signal.org/blog/blur-tools](https://signal.org/blog/blur-tools/)) **[vendor]** |
| YouTube Studio face blur | n/a | no strength setting documented | user-adjustable box | [support.google.com/youtube/answer/9057652](https://support.google.com/youtube/answer/9057652) **[vendor]** |

### What this suggests for Garim (all **inference**, for the design to decide)

- **Define strength relative to the face box, not in pixels.** Every tool above uses fixed
  pixels, so its strength falls as the face gets closer. Signal's whole-image blur
  (σ-radius about 25/300 ≈ 8 % of the long side) is the one that scales with the frame.
- **Mosaic.** Humans: 8 px/face is near chance for unfamiliar matching (Bindemann);
  ≥15-18 px/face is still identified (Bachmann). Machines: about 6×7 blocks still
  identify in a closed set (McPherson). So 보통 should be at most about 8 blocks across
  the *enlarged* box, with 크게 coarser and 잘게 never finer than about 12. Use area
  averaging (blurcam) rather than one-pixel sampling (deface). Anchor the grid to the
  image, not to the moving box (unverified; it reduces the sub-block shifts that video
  motion exposes, cf. Lander).
- **Whole-frame "strong blur" (FaceNotFound).** For the residual to fall below about 8
  cycles per face at the largest plausible face (about half the frame height), the
  Gaussian σ must be a sizeable fraction of the frame. Signal's 8 % of the long side is
  the only shipped whole-image precedent.
- **Coverage area.** Both deface (1.6×) and blurcam (padding 0.3-0.5) cover more than the
  box, and Demanet shows the area matters.
- **Never call it irreversible or anonymous.** blurcam's README and Signal's blog both
  say so in plain words, and McPherson shows why.

---

## Q4. Considered Options for the two ADR questions

### ADR question A: where mask and emoji artwork comes from

1. **Garim draws its own mask and emoji art** (SVG source, PNG rendered), recorded like
   `assets/backgrounds/README.md`.
   - Verified: how the repository records its own drawings [source].
   - Precedent for a GPL app shipping its own mask set: none found. Webcamoid used CC0
     clipart instead.
2. **Noto Emoji `2D/svg` (Apache-2.0)** for emoji, rasterised at build time.
   - Verified: licence [licence], the U+1F637 file, the README/root-LICENSE discrepancy
     [source], FSF compatibility [vendor].
   - Requires the Apache-2.0 text and a statement of changes.
3. **Twemoji (CC BY 4.0)**.
   - Verified: licence [licence] and FSF compatibility [vendor].
   - The attribution rule ("About section is fine") comes from the README.
4. **Fluent Emoji (MIT)**, which has three 2D styles and 3D.
   - Verified: licence [licence] and the file layout [source].
   - "MIT for art is acceptable" is inference.
5. **OpenMoji (CC BY-SA 4.0)**.
   - Verified: licence [licence] and the FSF/CC one-way GPLv3-only statement [vendor].
   - Rejected for modified or embedded use under GPL-3.0-or-later.
6. **CC0 clipart (openclipart, as Webcamoid did)** for mask shapes.
   - Verified: Webcamoid's README.txt [licence].
   - The CC0 of each openclipart item was not checked.
7. Rejected after verification:
   - Streamlabs masks: all rights reserved [source].
   - avatarify: CC BY-NC [licence].
   - Tossface: no modification [licence].
   - Jeeliz demo masks: licence fine [README]; design and wording issues are inference.
   - Jitsi/BBB: backgrounds of unrecorded provenance [source].

### ADR question B: how 마스크 works before 4B

1. **A 2D mask placed by a similarity transform fitted to the five points.** Roll comes
   from the points; scale and extent are clamped to at least the enlarged detector box;
   the transform parameters go through a One Euro filter.
   - Verified in source: OpenCV `alignCrop`/Umeyama on YuNet's columns, InsightFace
     `estimate_norm`, dlib chips, MediaPipe roll from the eyes and scale from the box,
     MediaPipe One Euro with object-scale velocity.
   - Yaw handling: no precedent found (searches listed above).
2. **Roll only from the eyes, size and position from the box** (MediaPipe ROI pattern),
   with the mask artwork stretched into a rotated, scaled box.
   - Verified in source (MediaPipe pbtxt 16-46).
   - Simpler than option 1 and robust to a hidden eye.
3. **Axis-aligned image in the box** (Webcamoid pattern).
   - Verified in source.
   - Ignores roll.
4. **Fall back to 얼굴 전체 until 4B**: show the mask colour as an opaque, enlarged
   box/ellipse.
   - Precedent: deface `solid` and blurcam `censor`/`max-privacy`, both verified in
     source. No precedent was found for "mask mode that silently shows a different cover".
     That is a UI question for A4/ui-spec.

Throughout, the claims verified only in a README or web page are marked [README] or
[vendor] above. Everything marked [inference] is unverified and is for the design and red
team to judge.
