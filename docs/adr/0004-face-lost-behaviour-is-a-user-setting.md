---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [UI red-team reviews in docs/ui-review/]
informed: [contributors]
---

# Face-lost behaviour is a user setting; Garim is an appearance tool, not an anonymity tool

## Context and Problem Statement

The first project rules treated Garim as an anonymity tool: "never emit a
frame in which the face may be uncovered", with the whole frame blanked
whenever the face was lost. The UI red-team reviews were written against
that premise and added a manual "hide whole picture" control, a danger-level
exposure alarm and warnings that the mask leaves the upper face visible.

The owner clarified the purpose: people use Garim so they do not have to
show their bare face and can look presentable, not to hide who they are.
Under that purpose a whole-frame blank is usually worse than what it
replaces, a manual whole-frame cover duplicates the meeting app's "stop
video", and identity-leak warnings are noise.

## Decision Drivers

- The stated purpose: comfort about appearance, not anonymity.
- The original requirement still holds: the mask must not come off when the
  face is partly hidden or briefly lost.
- Users differ on what should happen when the face cannot be found at all,
  so it should be their choice.
- Fewer states and controls for a non-technical user.

## Considered Options

1. Keep strict fail-closed: whole-frame cover whenever the face is lost.
2. Graded behaviour with one user setting for the "person present, face not
   found" case.
3. No fallback: draw the mask when a face is found, pass the frame through
   otherwise.

## Decision Outcome

Chosen option: "Graded behaviour with one user setting", because it keeps
the mask on through brief losses, avoids blanking the picture for ordinary
movement, and leaves the remaining judgement to the user.

Behaviour by situation:

| Situation | Output |
| --- | --- |
| Face found | Mask (or the chosen cover) on every detected face |
| Face briefly lost (turn, hand, partial exit) | Hold the mask at the predicted position and enlarge it for a grace period |
| Person present, face not found after the grace period | User setting: **strong blur (default)**, a whole-frame cover (solid frame or a chosen image), or show as is |
| Nobody in the picture | Pass the scene through (with the background effect) |
| Start-up, device or resolution change, pipeline error | Neutral frame until the first processed frame; an error never falls through to the raw frame |

After an error of the tracker (it has dropped every track: more faces
than its limit, or more held and new tracks together than the limit),
neutral frames continue for one grace period, as after a frame refused
for too many tracks: with its tracks gone, a face seen just before can no
longer be held and covered. A tracker error with a capture time earlier
than the last one makes only its own frame neutral and opens no such
period; one on a new capture generation starts that generation first
and then opens it, and the generation's start-up time still counts from
its first processed frame. Other pipeline errors keep the rule of the table
(maintainer, 2026-12-02; issue #112).

"Strong blur" blurs the whole frame strongly, so no part of the picture is
recognisable in detail while the call still looks alive.

Removed from the design: the manual whole-frame cover and its hotkey, the
"Whole picture hidden" tray state, the danger-level exposure alarm (replaced
by a quiet notice that the meeting app is using the normal camera), and
warnings that a mask leaves the eyes and forehead visible.

### Consequences

- Good, because ordinary movement no longer blanks the picture and the UI
  loses a state, a control and an alarm.
- Good, because the grace-period machinery from the research (low-threshold
  detection, tracker lost buffer, landmark presence, pose/segmentation
  fallback) is unchanged; only the last step became a setting.
- Bad, because with "show as is" selected the bare face is sent when the
  face cannot be found; this is the user's explicit choice and the status
  line says so while it happens.
- Bad, because Garim must not be described as protecting identity; README
  and UI copy say "cover", not "anonymise".
- License consequence: none.

### Confirmation

State-machine tests cover each row of the table for each setting value,
including "inference errors or times out" (never the raw frame) and
"show as is" (raw frame only in the person-present-face-not-found row).

## Pros and Cons of the Options

### Strict fail-closed

- Good, because it is the simplest promise to state.
- Bad, because it blanks the picture for ordinary movement and solves an
  anonymity problem the product does not have.

### Graded behaviour with one setting (chosen)

- Good, because it matches the purpose and keeps one understandable choice.
- Bad, because the state machine has more rows to test.

### No fallback

- Good, because it is trivial.
- Bad, because the mask would visibly drop on every turn of the head, which
  the original requirement forbids.

## More Information

- Supersedes the "fail closed" wording in the first version of `CLAUDE.md`
  and `.claude/rules/privacy-invariants.md`, and the whole-frame last step
  described in `reports/가림 캠 필터 공개코드 조사.md` (sections 1 and 9);
  the report is kept as research history.
- 2026-11-29: the whole-frame cover may show an image the user chose
  instead of a solid colour (`docs/ui-spec.md` section 7). It replaces the
  whole frame like the solid one, so the decision above is unchanged.
- 2026-11-30, a face lost among several past the grace period: while another
  face is detected or held, only its remembered region stays covered, under
  every setting and with no time limit, until a face is detected there or the
  camera is reopened; with nobody detected or held, the rows above apply. A
  new face with no free record gets the neutral frame; no record is dropped.
- `docs/ui-spec.md` (v3) and `docs/ui-review/` (reviews written under the
  earlier premise).
