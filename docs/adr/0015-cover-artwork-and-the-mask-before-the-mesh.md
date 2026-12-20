---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [roadmap track A3 and phase 4B, docs/ui-spec.md section 4, ADR-0004, ADR-0005, ADR-0006, licensing.md]
informed: [contributors]
---

# Garim draws its mask, takes its emoji from Noto, and places both from the face box until the mesh exists

> Superseded for the Mask style by ADR-0025 (2026-12-07): the mask is a
> 3D mesh placed by the head's pose. The emoji covers are unchanged.

## Context and Problem Statement

Track A3 starts with an ADR on two things: where mask and emoji artwork
comes from, and how the default cover 마스크 works before the 3D mask of
phase 4B exists. In phase 1 the only model is YuNet (ADR-0006): a face
box and five points (eyes, nose tip, mouth corners), no mesh.

## Decision Drivers

- Invariant 1: while a face is found it is covered, whatever the artwork
  (note of 2026-12-20: with the exception of ADR-0004's amendment of
  2026-12-20, a candidate first seen beside a confirmed face).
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
  `assets/covers/mask/` and a PNG rendered from it, both committed, part
  of the project under its licence. The six colours of ui-spec 4 are
  applied when drawing, not kept as six files.
- **Emoji artwork** is six files from Noto Emoji's `2D/svg/` (Apache-2.0
  by that folder's own `LICENSE`), unmodified, under
  `assets/covers/emoji/` with that licence text and a `SOURCES.md` giving
  the commit and each file's hash, plus a PNG rendered from each once and
  committed (a rendering is the licence's "Object form"; the SVG stays
  as it is). No build step renders them and no dependency is added; the
  offline tool is named in `SOURCES.md`. Noto's PNG and 3D sets are not
  used: its README and its root licence file disagree about them. The six
  are chosen in A3's design with A4, leaving out the face with a medical
  mask. Accepting this ADR approves bundling these files and adds
  `assets/covers/` to the layout in `CLAUDE.md`; `license-auditor` reviews
  the change that adds them.
- **The cover is the shape, not the picture.** Every cover first fills an
  opaque region that contains the cover region of `garim-core` (the face
  box grown by the safety margin), taken unsmoothed on every frame, also
  the held and enlarged region while `Holding`. Mask or emoji artwork is
  drawn on top of that fill and never replaces it, so transparent,
  lagging or missing artwork shows the fill, never the face.
- **Placement (b).** The artwork's rectangle follows the cover region;
  its roll is the angle of the line between the two eye points; size and
  position come from the region alone. MediaPipe builds its face region
  this way (roll from the eyes, scale from the box, times 1.5). Without
  usable eye points (`Holding`, or a turned head) the artwork keeps the
  region and stands upright; when eye points count as usable is set in
  A3's design, with precedent or the searches tried.
- **Steadiness.** Only the artwork's position, size and roll pass through
  a One Euro filter (Casiez, Roussel and Vogel, CHI 2012), one state per
  track, reset for a new track. It is written in `garim-render` after
  MediaPipe's (`mediapipe/util/filtering/one_euro_filter.cc` L95-123,
  Apache-2.0: the formulas, with time passed in, and speed divided by the
  object's size); the authors' BSD-3-Clause crate would be a dependency
  for about thirty lines. Parameters are set in A3's design.
- **Left to A1's design**, with the research already collected: how
  strong blur and mosaic must be to count as covered. No source states a
  safe threshold; tools fix strength in pixels, which weakens as a face
  nears the camera, so the note suggests strength relative to the box.

### Consequences

- Good, because coverage never depends on artwork or on five noisy
  points, and nothing with an unclear licence is bundled.
- Bad, because the mask does not follow yaw or pitch until 4B and looks
  flat on a turned head, and Garim owns drawing its masks.
- License consequence: six Apache-2.0 SVG files, PNGs rendered from them
  and the licence text (compatible with GPL-3.0, per the FSF); own
  drawings under GPL-3.0-or-later. No dependency is added.

### Confirmation

A3's tests: for 마스크 and 이모지, "model returns nothing" and "model
errors or times out" (ADR-0004); a property test that the fill contains
the grown box for any five points, eyes that coincide included;
`fill_contains_box_on_the_frame_of_a_large_jump`; a new track starts with
a fresh filter; golden images on synthetic faces at three roll angles and
while `Holding`. `license-auditor` on the asset change.

## Pros and Cons of the Options

- **(3) Twemoji** (CC BY 4.0) and **(4) Fluent** (MIT) are usable; Noto
  is taken because Apache-2.0 assets with a notice are already how Garim
  bundles MediaPipe's files. **(5) OpenMoji** (CC BY-SA 4.0) can become
  GPLv3 only, not "or later". **(6)** Webcamoid ships openclipart masks
  as CC0; each picture's status would have to be checked one by one.
- **(a)** OpenCV, InsightFace and dlib fit a similarity transform to five
  points, to align a crop. Bad here (our inference): it takes scale from
  the eye distance, which shrinks when the head turns, while the box does
  not.
- **(c)** Webcamoid. Bad: ignores a tilted head.
- **(d)** deface and blurcam offer a solid cover. Bad: 마스크 would be
  the same picture as 얼굴 전체 until 4B.

## More Information

Sources with commits and lines:
`research_notes/가림 캠 필터 공개코드 조사/cover_artwork_and_2d_mask.md`.
Relates to ADR-0004, ADR-0005 and ADR-0006; phase 4B replaces the
placement, not the rule that the cover is the shape.

## Amendment (approved by the maintainer on 2026-12-11): the emoji alone covers

This amendment changes what "covered" means under the style 이모지, so it
needed the maintainer's explicit approval (`privacy-invariants.md`). It
applies to 이모지 only; the 2D mask artwork, the whole-frame covers and
every fallback keep their fill as decided above.

**Asked and answered.** The maintainer, unprompted, on 2026-12-11:
"그냥 얼굴 가리기랑 이모지로 가리기에 색네모로 더 가려져 있던데 이부분
해결해야 할 것 같아. 그냥 얼굴가리기 기능은 제거하자." (Under 얼굴 전체
and 이모지 a coloured square covers the face region; under 이모지 it is
the fill this ADR drew behind the emoji. They want it gone, and the
style 얼굴 전체 removed.) Asked the same day, as recorded (the question
was put in Korean; the record is the English one): "(1) under
이모지, in place of the coloured square: 가 = a blur of the region under
and around the emoji (recommended), 나 = nothing (told: where the emoji
does not cover, on a fast move or at its edge, part of the face can show
as it is; this loosens 'a found face is covered' for the emoji style and
the rule's sentence must change)". Answered: "1. 이모지 뒤 아무것도
안깜" (nothing behind the emoji).

**What changes, for 이모지 only.**
- No fill is drawn under the emoji. The emoji alone is the cover: drawn
  exactly as before (the square on the region's longer side, its roll
  from the eye line, the One Euro filter per track), over the camera
  picture. A part of a found face the emoji does not reach, lags behind
  or leaves transparent stays visible, by the maintainer's choice.
- The defence blur: a region for which no emoji can be drawn at all (a
  square under two pixels a side, a placement that is not finite, or one
  that misses the frame; none comes from the detector's regions today)
  is blurred over its
  region by the same blur the health-mask style uses for a face that gets
  no mask, so a found face is never left with no cover at all (note of
  2026-12-20: except as ADR-0004's amendment of 2026-12-20 says). It is
  never triggered by how much of the face the emoji covers. This is the
  coordinator's own choice, not the maintainer's.
- A frame so drawn is a covered frame, not the raw frame. The rule text
  of `CLAUDE.md` invariant 1 and of `privacy-invariants.md` (`Covered`,
  `Holding`) says so with this amendment.

**What in this ADR no longer holds for 이모지.**
- The note under the title, "The emoji covers are unchanged.": they
  changed, by this amendment.
- Decision Drivers, "while a face is found it is covered, whatever the
  artwork": under 이모지 the cover is the artwork.
- Decision Outcome, "The cover is the shape, not the picture. Every
  cover first fills an opaque region ... shows the fill, never the
  face.": not for 이모지; the 2D mask and the fallbacks keep it.
- Consequences, "coverage never depends on artwork or on five noisy
  points": under 이모지 coverage depends on the artwork, and the roll
  taken from the eye points changes what is covered.
- Confirmation: the property test "the fill contains the grown box for
  any five points" is kept for the styles that fill and, for 이모지, only
  asserts that the draw succeeds with every pixel opaque;
  `fill_contains_box_on_the_frame_of_a_large_jump` is kept for the 2D
  mask and dropped for 이모지. The smoothing was chosen when the fill made
  its lag harmless; under 이모지 the lag now shows the face for those
  frames, by the maintainer's choice. Whether the emoji should follow the
  raw box instead is an open question, below.
- More Information, "phase 4B replaces the placement, not the rule that
  the cover is the shape": the rule no longer holds for 이모지.
- "Placement (b)" and "Steadiness" are unchanged.
- Option (d) and the mentions of 얼굴 전체: the style 얼굴 전체 is removed
  in the pull requests that follow this one. A stored `whole-face`
  setting then reads as 모자이크, the remaining style that covers the
  whole region, with one warning: the default 마스크 (the health mask)
  leaves the eyes and forehead visible, so a user who chose a cover of
  the whole face would be shown more without seeing why. This is the
  coordinator's own choice, not the maintainer's.

**Considered options.**
- 가, a blur under and around the emoji: declined by the maintainer.
- 나, nothing under the emoji: chosen.
- Unchanged (the fill under the emoji): rejected by the maintainer's first
  message.

**Precedents** (read at pinned sources). Size: deface draws its picture
over the detection box grown by 0.3 of the box on each side, 1.6 times
the box, stretched to it
([deface.py#L21-L28](https://github.com/ORB-HD/deface/blob/09b670db307b970cff6fad1848cf04d5f0810ec4/deface/deface.py#L21-L28));
MediaPipe takes the box's longer side squared and times 1.5 as "the
entire face"
([face_detection_front_detection_to_roi.pbtxt#L34-L44](https://github.com/google-ai-edge/mediapipe/blob/v0.10.14/mediapipe/modules/face_landmark/face_detection_front_detection_to_roi.pbtxt#L34-L44));
Webcamoid stretches its picture into the detection box at 1.0
([facedetectelement.cpp#L345-L363](https://github.com/webcamoid/webcamoid/blob/9.4.0/libAvKys/Plugins/FaceDetect/src/facedetectelement.cpp#L345-L363));
Signal blurs a square of 2.8 eye distances moved down by 0.4
([AndroidFaceDetector.java#L63-L72](https://github.com/signalapp/Signal-Android/blob/ad9eb06ab03f3b7a6e57804a0a412dbcf43a54df/lib/image-editor/src/main/java/org/signal/imageeditor/core/AndroidFaceDetector.java#L63-L72));
none sizes a picture by its own opaque part. Motion: deface and Webcamoid
use each frame's raw box with no smoothing, while MediaPipe's face effect
smooths with a filter that relaxes on fast motion
([face_landmarks_smoothing.pbtxt#L11-L24](https://github.com/google-ai-edge/mediapipe/blob/v0.10.14/mediapipe/graphs/face_effect/subgraphs/face_landmarks_smoothing.pbtxt#L11-L24)),
Streamlabs' face masks smooth position five times faster than rotation
([DetectionResults.cpp#L360-L385](https://github.com/stream-labs/facemask-plugin/blob/ac4808aae14ccaa05c6b2c3971db898a06444ddc/smll/DetectionResults.cpp#L360-L385))
and obs-detect's Kalman tracker, off by default, lags
([Sort.cpp#L24-L69](https://github.com/royshil/obs-detect/blob/a4f4928e26b915ceaf0fc2d545d284ca1ea4bbfa/src/sort/Sort.cpp#L24-L69)).
Loss: deface, Webcamoid and MediaPipe hold nothing (Webcamoid passes the
raw frame,
[facedetectelement.cpp#L312-L319](https://github.com/webcamoid/webcamoid/blob/9.4.0/libAvKys/Plugins/FaceDetect/src/facedetectelement.cpp#L312-L319)),
obs-detect draws an unmatched track at its predicted place for 10 frames
([Sort.cpp#L194-L208](https://github.com/royshil/obs-detect/blob/a4f4928e26b915ceaf0fc2d545d284ca1ea4bbfa/src/sort/Sort.cpp#L194-L208))
and Streamlabs keeps the last pose for 30
([DetectionResults.cpp#L204-L232](https://github.com/stream-labs/facemask-plugin/blob/ac4808aae14ccaa05c6b2c3971db898a06444ddc/smll/DetectionResults.cpp#L204-L232));
none enlarges the cover during a loss, as Garim's hold does. Signal,
obs-detect and Streamlabs were read, not copied (Signal is AGPL-3.0,
obs-detect GPL-2.0, Streamlabs' facemask-plugin GPL-2.0).

**Seen and confirmed.** Before this change merged the maintainer was shown
pictures of it on sample clips (each emoji with and without the fill; a
smiley and the cat at the three sizes of 가리는 범위; a face turned
aside, one half out of the frame, a small far one, two people; fast
movement) and the share of the detection box left uncovered (the cat
2.2 % at the default size and 14.2 % at the smallest; a smiley 0 and
3.8 %), and asked again: the emoji alone, or a blur under and around it;
and whether to draw the animal emoji larger and centred on their opaque
face (measured: the largest fully opaque disc over the picture's side is
0.87 for the smileys, 0.77 for the panda, 0.72 for the dog and 0.69 for
the cat, which also sits low). Answered on 2026-12-11: "1. 나 / 2.
그대로": the emoji alone; the animals stay as they are.

**Left open.** Following the raw box instead of the filter (no lag on a
fast move, more jitter): to be put to the maintainer with a measurement
on the sample clips.

**Stated limits.**
- On a still face the emoji's opaque part can be smaller than the face
  box: with a smiley at the default size its opaque disc is about 1.39
  box sides, under a square box's diagonal of 1.41, so the box's corners
  show; with the animals more than corners (forehead, chin or the sides)
  can show all the time.
- A face partly out of the frame: the detector's box is clamped to the
  frame, so the emoji sits on the visible part's box, shifted inward, and
  the face's outer strip shows. A fix belongs to the detector's box.
- On a fast move the emoji lags behind the face for some frames, and the
  face shows for those frames.

**Status.** Approved by the maintainer on 2026-12-11 (the message and the
answer above).
The defence blur and the reading of a stored `whole-face` as 모자이크 are
the coordinator's own choices.

## Amendment (2026-12-15, on the maintainer's answers of that day): the user's own picture

The 이모지 row gains a seventh choice: a picture the user picked
(ADR-0030). It is drawn exactly as an emoji is: the same square, roll
and steadiness, with nothing under it. It is not one of the six bundled
files and is held apart from them; with the choice made and no picture
held, a found face is blurred over its region, as a face whose emoji
cannot be drawn is.

The six bundled pictures were measured (above: the opaque disc each one
has). A user's picture is not: any picture with at least one pixel to
draw is accepted (the maintainer's choice among three: refuse under a
line, warn once, or accept and say so). Garim measures the largest
fully opaque disc centred on the normalised picture, as a share of its
side; the least of the six bundled ones is the cat's, 300 of its 512
pixels (0.5859375; `OWN_LINE`), which a test holds equal to the measure
of the bundled file. While a
picture under that line covers a face, the status line says
"내 그림이 얼굴을 다 가리지 못해요". The window derives this from the
state "a face is covered", the stored choice and the measure taken when
the picture was installed; it may also show on a frame in which the
picture could not be drawn and the region was blurred, which errs
toward saying more.

The Confirmation's "every pixel opaque" speaks of the six bundled
pictures. For an own picture the tests assert the draw, the blur when
no picture is held, and that the line equals the least bundled measure.

