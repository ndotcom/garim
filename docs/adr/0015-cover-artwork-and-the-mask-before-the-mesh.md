---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [roadmap track A3 and phase 4B, docs/ui-spec.md section 4, ADR-0004, ADR-0005, ADR-0006, licensing.md]
informed: [contributors]
---

# Garim draws its mask, takes its emoji from Noto, and places both from the face box until the mesh exists

## Context and Problem Statement

Track A3 starts with an ADR on two things: where mask and emoji artwork
comes from, and how the default cover 마스크 works before the 3D mask of
phase 4B exists. In phase 1 the only model is YuNet (ADR-0006): a face
box and five points (eyes, nose tip, mouth corners), no mesh.

## Decision Drivers

- Invariant 1: while a face is found it is covered, whatever the artwork.
- Invariant 5: every bundled file has a licence Garim may redistribute.
- The default cover must not jump or flicker, and must hold when the head
  turns.

## Considered Options

Artwork: (1) own drawings; (2) Noto Emoji's SVG files; (3) Twemoji;
(4) Fluent Emoji; (5) OpenMoji; (6) CC0 clip art.
Placement before 4B: (a) a similarity transform fitted to the five points;
(b) roll from the eyes, size and position from the box; (c) an upright
image in the box; (d) no mask yet: 마스크 shows 얼굴 전체.

## Decision Outcome

Chosen: own drawings for the mask and Noto Emoji's SVG files for the
emoji; placement (b).

- **Mask artwork** is drawn for Garim, as the drawn backgrounds are
  (`assets/backgrounds/README.md`): an SVG source per shape under
  `assets/covers/mask/`, part of the project under its licence, with the
  six colours of ui-spec 4 applied when drawing, not six files.
- **Emoji artwork** is six files from Noto Emoji's `2D/svg/` (Apache-2.0
  by that folder's own `LICENSE`), unmodified, under
  `assets/covers/emoji/` with that licence text and a `SOURCES.md` giving
  the commit and each file's hash, rendered to pixels at build time.
  Noto's PNG and 3D sets are not used: its README and its root licence
  file disagree about them. The six are chosen in A3's design with A4.
  Accepting this ADR approves bundling these files; `license-auditor`
  reviews the change that adds them.
- **The cover is the shape, not the picture.** Every cover first fills an
  opaque region that contains the face box grown by the safety margin
  (the cover region of `garim-core`); mask or emoji artwork is drawn on
  top of that fill, in the mask's colour or a neutral one. Transparent or
  missing artwork therefore shows the fill, never the face. This is what
  the two mandatory tests check for 마스크 and 이모지.
- **Placement (b).** The artwork's rectangle is the cover region; its
  roll is the angle of the line between the two eye points; size and
  position come from the box alone. MediaPipe's face region is built this
  way (roll from the eyes, scale from the box, times 1.5). When the eye
  points are closer together than a set fraction of the box width (a
  turned head) the roll is held at its last value, then eased to upright:
  no source was found that handles a turned head from five points.
- **Steadiness.** Position, size and roll pass through a One Euro filter
  (Casiez, Roussel and Vogel, CHI 2012), written in `garim-render` from
  the paper, with speed measured relative to the box size as MediaPipe
  does. Its parameters are set in A3's design, with the time passed in.
- **Left to A1's design**, with the research already collected: how
  strong blur and mosaic must be to count as covered. The research found
  no stated safe threshold; tools fix strength in pixels, which weakens
  as a face nears the camera, so strength relative to the face box is
  what the note suggests.

### Consequences

- Good, because coverage never depends on artwork or on five noisy
  points, and nothing with an unclear licence is bundled.
- Bad, because the mask does not follow yaw or pitch until 4B and looks
  flat on a turned head, and Garim owns drawing its masks.
- License consequence: six Apache-2.0 SVG files with their licence text
  (compatible with GPL-3.0, per the FSF); own drawings under
  GPL-3.0-or-later. No dependency is added.

### Confirmation

A3's tests: for 마스크 and 이모지, "model returns nothing" and "model
errors" (ADR-0004); a property test that the opaque fill contains the
detection box for any five points, including eyes that coincide; golden
images on synthetic faces at three roll angles; the filter's step
response with time passed in. `license-auditor` on the asset change.

## Pros and Cons of the Options

- **(3) Twemoji** (CC BY 4.0) and **(4) Fluent** (MIT) are usable; Noto
  is taken because Apache-2.0 assets with a notice are already how Garim
  bundles MediaPipe's files. **(5) OpenMoji** (CC BY-SA 4.0) can become
  GPLv3 only, not "or later". **(6)** Webcamoid ships openclipart masks
  as CC0; each picture's status would have to be checked one by one.
- **(a)** OpenCV, InsightFace and dlib fit a similarity transform to five
  points, to align a crop for recognition. Bad here: one hidden eye moves
  the whole fit, and the cover would follow it.
- **(c)** Webcamoid. Bad: ignores a tilted head.
- **(d)** deface and blurcam offer a solid cover. Bad: the default mode
  would silently show another cover than its name says.

## More Information

Sources with commits and lines:
`research_notes/가림 캠 필터 공개코드 조사/cover_artwork_and_2d_mask.md`.
Relates to ADR-0004, ADR-0005 and ADR-0006; phase 4B replaces the
placement, not the rule that the cover is the shape.
