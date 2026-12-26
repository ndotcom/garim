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
| Person present, face not found after the grace period | User setting: **strong blur (default)**, a whole-frame cover (a solid black frame; until 2026-12-14 a solid colour or a chosen image: the amendment of that day), or show as is |
| Nobody in the picture | Pass the scene through (with the background effect) |
| Start-up, device or resolution change, pipeline error | Neutral frame until the first processed frame; an error never falls through to the raw frame. A loop that is only late holds its last sent frame up to a bound, then sends the neutral frame (amendment of 2026-12-03) |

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
including "inference errors" (the neutral frame at once; never the raw
frame) and
"show as is" (raw frame only in the person-present-face-not-found row).
The output loop's pipeline tests in `garim-app` cover "inference does
not answer": the last sent frame is sent again to its bound, then the
neutral frame (amendment of 2026-12-03).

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
  (Withdrawn on 2026-12-14: the whole-frame cover is a solid black frame
  and takes no picture; the amendment of that day.)
- 2026-11-30, a face lost among several past the grace period: while another
  face is detected or held, only its remembered region stays covered, under
  every setting and with no time limit, until a face is detected there or the
  camera is reopened; since the amendment of 2026-12-05, only a face whose track
  is confirmed is remembered; with nobody detected or held, the rows above apply. A
  new face with no free record gets the neutral frame; no record is dropped.
- `docs/ui-spec.md` (v3) and `docs/ui-review/` (reviews written under the
  earlier premise).

## Amendment, 2026-12-02: two more choices for a face that is not found

The maintainer asked for both.

**A picture as the whole-frame cover** (issue #50). The setting
"whole-frame cover" with the fill "image" now draws a picture, scaled
and cropped about its centre to fill the frame; no pixel of the camera
picture is sent. Until the user can choose one, the picture is a bundled
default (`assets/backgrounds/photos/living-room.jpg`, CC0). A picture
that cannot be read means the solid fill, and the status says the solid
cover is being sent. The picture is whatever it shows: a user's own
picture of a person is theirs to choose.

**The last covered frame held still.** A fourth outcome for
`FaceNotFound`: Garim sends again the last frame its cover drew covered
(whether or not a consumer took it then), unchanged, for at most 60 seconds from that frame's capture, and then
the solid whole-frame cover. Rules that keep it inside invariant 1:

- A frame is kept only when the output was `Covered` and every cover
  region in it came from a detection in that same frame. A `Holding`
  frame, or a `Covered` one that also carries a remembered face at its
  last place, is not kept: its covers sit where a face was, not where
  one was seen.
- A frame sent under "show as is", `NoPerson` or as the neutral frame is
  never kept. The kept frame carries its capture generation and is not
  used in another one (a camera that failed and came back starts anew).
- The kept frame carries its capture time and is judged against the
  bound by that time, so it can never be older than 60 seconds whatever
  happened in between. With no kept frame, or one too old, the solid
  cover is sent and the reported state is the solid cover's.
- One covered output frame is held for re-sending, in memory only, in a
  buffer the cover owns; it is never written, logged or sent anywhere
  but as output. (The window's preview and the capture pool also hold
  frames for a moment; this is the one held to be sent again.)

The stated limit: holding one frame still stretches whatever that frame
did not cover (a person who had just entered and was not yet detected,
a face at the edge, or part of a face whose head had begun to turn)
from one frame to as long as the hold lasts. That is why
the bound exists and why it ends in the solid cover, not in the blur.
Since the amendment of 2026-12-05, a face lost past the grace period is
remembered only if its track was confirmed, so a kept frame may also leave
bare a face that was detected and then not remembered, for as long as the
hold lasts.

Neither choice asks for confirmation when chosen (only "show as is"
does): neither sends a bare face on purpose.

Considered and not taken: keeping `Holding` frames too (the last one is
the likeliest to have missed the face); no bound (a frozen picture of a
room the user has left); ending in the strong blur (it would send live
camera pixels after a state that sent none). Precedents (read 2026-12-02 at the commits named): holding the last
frame is common, a bound on it is not.
- OBS Studio keeps a source's last frame for as long as the device stays
  silent: libobs has no timeout (an explicit
  `obs_source_output_video(source, NULL)` clears the picture)
  (<https://github.com/obsproject/obs-studio/blob/0b2c85845e20f41c612cfe2583e380bd436b6b3c/libobs/obs-source.c>).
- WebRTC's zero-hertz mode re-sends the last frame every second without
  end, for screen sharing
  (<https://webrtc.googlesource.com/src/+/db2fab0f9df9c556dee402ada2004c44c9c68472/video/frame_cadence_adapter.h#40>).
- The obs-freeze-filter's duration is optional (0 is unlimited) and live
  video returns when it ends
  (<https://github.com/exeldro/obs-freeze-filter/blob/5de212bd067672f9349a85e0494a65c8b0156bd4/freeze-filter.c>).
- FrostCam holds its frame until the user resumes
  (<https://apps.apple.com/app/id6763508388>, the vendor's listing).
- Where a hold does end, what follows is black or a placeholder, never a
  blur: a muted track gives black frames
  (<https://www.w3.org/TR/2026/CRD-mediacapture-streams-20261119/>);
  OBS's virtual camera shows its placeholder image, or mid-grey
  without one, when OBS is not sending
  (<https://github.com/obsproject/obs-studio/blob/0b2c85845e20f41c612cfe2583e380bd436b6b3c/plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp#L293-L319>).
- obs-backgroundremoval reuses its last mask with no age limit when
  inference fails, and passes the raw frame through when rendering
  fails: the behaviour Garim's invariant exists to avoid
  (<https://github.com/locaal-ai/obs-backgroundremoval/blob/4b9a7ee6029ed0ede9f4ec8ede71243bdd5d739e/src/background-filter.cpp>).
None of these bounds a hold in seconds, and none says that a held frame
can show what the user did not mean to show: the 60 seconds, and the
rule on which frame may be kept, are Garim's own.

Entered on the maintainer's word of 2026-12-02 to proceed with the
wording still to be reviewed by them; they asked for both choices, the
60 seconds and the solid cover that follows.

## Amendment, 2026-12-03: a loop that is only late holds its last sent frame

Measured on 2026-12-03 with the maintainer in the picture and the
machine under other sessions' builds (load average 13 to 47): 42 drops to the neutral frame in
four and a half minutes, no capture error, no dropped pair; on a quiet
machine none in three minutes. The drops were the output's two "late"
paths: no processed frame within the output limit (333 ms), and a frame
older than that when taken or after drawing. The maintainer decided that
a grey flash for mere lateness is the worse outcome ("이전프레임을 그냥
유지하는 쪽으로"), and, the same day, that such a visible glitch is a
failure of the product's purpose as a bare face is.

**What changes.** Errors are as before: a capture error, a model error
or a reported timeout and a policy `Neutral` give the neutral frame,
checked before any age; so do a send error and a start that found no
feed. Two things change for a loop
that has no error and is late:

1. *A late frame is still sent.* A frame is handed over with the plan
   made for it, so its cover is right for its picture however old it
   is. It is sent while it is at most the hold bound old by its
   capture, before and after drawing. Not so a frame whose plan is "the
   last covered frame held still" (its kept frame's sixty seconds are
   judged against this frame's capture) or whose plan was made under
   settings that are no longer current: those keep the output limit.
2. *When no frame comes, the last one is sent again.* The transport
   sends again, with a new stamp, the bytes of the last frame it sent.
   What may be sent again is the transport's to decide, not the
   caller's: its staging buffer is marked sendable only by a send that
   ended "sent", and the mark is cleared before every composition, by a
   stop and by a start that opens a new feed. So bytes that were
   composed and never sent (a cover that copied the picture and then
   panicked; a dropped or refused send) cannot leave. The output asks
   for it about twice per driver window (9/20 of the output limit),
   and only while: the last frame sent was a processed one and not the
   neutral frame; it does not show the kept frame of the freeze
   setting; it was planned and drawn under the settings that are
   current; the inference thread has neither panicked nor ended since
   (after the panic is caught); nothing has asked for a neutral frame
   (a send error, a start that opened a new feed; after a start that
   found no feed the transport has nothing to send again, which ends
   the hold the same); and the frame is at most the hold bound old
   by its capture, on the pipeline's clock, which counts sleep. A hold
   that may not go on sends nothing more by itself; the neutral frame
   then comes at the output limit after the last attempt to send, as
   before this amendment, plus scheduling and send time. A start that
   changes nothing while feeding does not end a hold; a stop, or a
   start that opens a new feed, does. A device that is switched or
   reopened gives capture errors within the capture timeout, and those
   end it. Capture errors reach the output only through the inference
   thread, so while inference is busy in a long run the last frame can
   be sent again until the inference thread next reads the capture
   after that run (up to the capture timeout after it returns), or the
   one-second bound passes; the capture-timeout figure assumes
   inference is not busy.

**The bound is one second**, to be confirmed by the log's own counts of
how long late stretches are (step 0 of the task). Measured on 2026-12-03
on macOS with the loop's threads raised (#325), one reader, nine
minutes at a load average up to 78: no late pair and no gap, so the
counts gave no distribution and the bound stands unmeasured. Precedents
(`research_notes/가림 캠 필터 공개코드 조사/slow_loop_precedents.md`,
each source pinned there): virtual-camera drivers that
re-send while their producer is alive mostly have no bound (OBS's
Windows filter, akvirtualcamera, v4l2loopback's `sustain_framerate`);
Unity Capture re-sends for 1000 ms and then shows an error pattern;
OBS's macOS extension sends nothing, its older plug-in nothing for five
seconds. Most use a placeholder only for a producer that stopped;
Unity Capture, OBS's older plug-in and v4l2loopback's `timeout` show
one after a delay. Garim takes the shortest bound found: its picture may be the
only sign of its user to others, and a still that is long stale
misleads more than a grey frame; the policy's grace period and its
plan-age limit are half a second. The refresh interval follows the
drivers' own repeat timers (Unity Capture waits 200 ms per miss;
v4l2loopback's sustain timer is one and a half frame periods). In the measured run 27 of 32 neutral spells were at most a
second long.

**What it does not change.** No frame is sent that the cover policy had
not decided for that very frame; an old cover is never put on a new
picture. The drivers are untouched: their timeout still replaces the
picture of a host that is absent, hung in its output or stopped within
333 ms. ADR-0011's and ADR-0021's sentences on the host's duty ("never
leave a reader on a stale picture") are amended by this one: with a
host that sends again, a consumer sees a frame at most the bound plus
the driver's 333 ms window old, plus scheduling and send time. ADR-0022's `timeout` stays 333 ms; the
sending of a late frame under its own plan is the same on every
system; sending the last frame again is for macOS and Windows and is
not built for Linux (issue #327), where a loop with no new frame goes
neutral at the output limit as before.

**Confirmation.** `VirtualCamera::resend` with its contract and the
staging mark's unit tests for every ending of a send; pipeline tests
in `garim-app` for each of these (a late frame inside the bound is sent
covered; the hold ends exactly at the bound; nothing is held after a
cover panic, a dropped send, a send error, a start, a settings change,
an inference panic or a wake from sleep; a frozen frame is not held);
no allocation while holding.

## Note, 2026-12-03: a capture timeout does not end a generation's run

A capture timeout does not end a generation's run: the policy keeps its
records and its neutral window through it, and the start-up time opens
again at the next frame with tracks, so that after a silence, as at the
start, a frame with no face detected or held is neutral for one grace
period. This amends the paragraph after the table: the start-up time
counts from the generation's first frame with tracks and again from the
first frame with tracks after a capture timeout. During the silence the
output is the neutral frame, as before, and a hold of the late-hold
amendment ends with the timeout, as before.

Given up by this: a remembered region is no longer forgotten by a
silence; it lasts until a detection ends it or the generation ends.
(Before, a capture timeout dropped it; a face the tracker had already
dropped, lost for over a second, was then left uncovered beside a
detected one.) Two consequences are stated: the run's latest
capture time is kept across a silence, so a frame with an earlier time
stays neutral until capture time has caught up; and a timeout reported
with the recovery `Restart` keeps the records as well, since a reopened
camera shows as a new generation. One sequence is less covered than
before and cannot occur with the clocks of ADR-0017: a held face, a
silence, a tracker error on a capture time that goes back, then a frame
with no tracks gives `Holding` with the held region where a reset gave
`Neutral`.

Precedent: no project read forgets its processing state for a short
stall of the same device (OBS never forgets a source on a stall, and
obs-backgroundremoval and obs-detect keep their processing state across
one; libwebrtc waits again after its timeout; Blink mutes a track and
unmutes it on the next frame, resetting only its frame-rate estimate;
SORT, ByteTrack and OC-SORT count frames, so a gap ages no track);
Garim keeps its neutral frame during the silence, which none of them
does.
Not changed: how long a remembered region may live at all, which is a
question for the cover policy as such.

## Amendment (proposed 2026-12-04, approved by the maintainer on 2026-12-05): only a confirmed face is remembered

This amendment weakens what this ADR's remembered region covers, so it needed the maintainer's explicit approval (`privacy-invariants.md`). The line "Approval" at its end quotes it. It is in force from the merge of the code that implements it.

**Decision.** A face lost for longer than the grace period is remembered at its last position only if its track is confirmed. The rest of this ADR stands: every detected face is covered in its frame; a lost face is held and enlarged for the grace period; once no face is detected or held, the user's setting decides the whole frame; errors give the neutral frame.

**The rule.**
- The tracker confirms a track when a run of its detections spans at least 0.3 seconds of capture time from its first to its latest detection, holds at least three detections, and has no two processed frames in a row without a detection of that track. One such frame is bridged; two in a row end the run, and the next detection starts a new one. A processed frame is one the tracker is updated for: a frame whose detection failed and a capture timeout are not misses. A confirmed track stays confirmed for as long as it lives.
- The cover policy keeps the confirmation in its record of the face from any frame it accepts. A tracker error or a refused frame does not take it away from the record. A new capture generation forgets every record and the tracker's tracks. A reset forgets the records and what was inherited; a track the tracker has confirmed by its own run and still reports is confirmed again in its new record. After a panic the tracker and the policy are both built anew and nothing is remembered.
- A detection that ends a confirmed remembered face (its box meets that face's remembered region) passes the confirmation to its own track, under the same track id too, while the tracker reports that track. A detection that meets a face still within its grace period passes nothing.
- A face that is not confirmed is covered while it is detected and held for the grace period, as before; after that it is not drawn and its record is freed. A predicted track the policy has no record of, lost for longer than the grace period and not confirmed, makes no record.
- The rule on which frame "the last covered frame held still" may keep is unchanged.

**What this costs.** Each applies while some face, a false one included, is detected or held. While none is, the setting decides the frame as before (a freed record that is made again within the tracker's own grace is held for the rest of it: more cover, never less).
1. A face seen for less than 0.3 seconds, or in fewer than three detections, and then lost for longer than the grace period, is not covered at its last position while it stays lost. Before, it was covered there with no time limit. A track that reaches confirmation only on frames the policy refuses (a frame refused because the table of faces is full), and that is not reported again on an accepted frame before the tracker drops it, is not remembered. After a capture error that resets the policy, a face that held its confirmation only by inheritance (often the user's own face found again under a new track) is, if lost again past the grace period, not remembered until its track is confirmed by its own run or inherits again.
2. Covers left behind by short tracks sometimes covered the user's own face by chance later, after it had moved and was not detected. Those chance covers go.
3. A confirmed face that jumps outside its old region, is seen there only briefly and is then lost is not remembered at its new place. (In a synthetic case: bare 65 frames against 20 at 10 frames a second, 195 against 60 at 30.)
4. The setting "the last covered frame held still" can be used far more often, and a frame it keeps can show, for up to its 60 seconds, a face that was detected and then not remembered. That is the setting's stated limit, reached in a new way.
5. A face whose track keeps restarting under new ids with fewer than three detections each, or that is detected only in a sparse pattern (two hits, then two misses), is never confirmed while that lasts. With random misses it depends on the processed rate: at 30 frames a second a miss rate of 0.5 failed 1 of 3 seeds and 0.6 failed 3 of 3; at 10 both confirmed. Lost, it is not covered at its last position for the whole loss. A face confirmed once keeps it, and passes it on.
6. The bridged miss is one processed frame, so its length in time follows the frame rate. At 3 frames a second, three detections with gaps of up to 0.67 seconds confirm; at 30, a gap of 0.1 seconds ends the run. The 0.3 seconds themselves are stricter at low rates: three detections take at least 0.67 seconds at 3 frames a second.
7. A single detection inside a confirmed face's remembered region (3.2 times the face box) ends that memory and takes its confirmation. If it was not a face (a hand, a poster), it is then remembered at its own box with no time limit, and the cover for the real face has moved with it, as any such detection already was before. Observed on the clip at 6 and 5 frames a second and at every third frame (one track each). The confirmation taken this way stays with that track while the tracker reports it, until a reset. As before, a remembered face whose region any detected box meets is forgotten, a confirmed second face included: its own record is kept, and nothing needs passing on.
8. Seen in practice (2026-12-04, an openly licensed web clip, measured in scratch): a second person's face at the frame's right edge, out of focus, detected three times in all at scores 0.32 to 0.39 (two short tracks, neither confirmed) and then missed for 0.40 seconds, is not covered during that time under this rule. Under the rule before, it was covered, by the remembered region a one-detection track had left on it, not by its own record. Of 30 events looked at that this rule adds over the rule before (a lost track whose last box has no region over it for at least 0.2 seconds): this one real face, one face on a display, 28 non-faces. A second mechanism, present before and unchanged, is why even a confirmed track would not have kept its cover here: at the frame's edge a lost face's enlarged region (3.2 times the box) is wide enough that the detection of another, well separated face meets it and ends the record. Measured remedies, not adopted: remembering unconfirmed faces at the frame's edge (4.5 % more held and remembered region time; it would not have kept this face's own record); that together with a narrower test for ending a record covers the face, at 34 % more region time than this rule, which is more than the rule before, nearly all of it on non-faces.

**What was measured, and what was not.** One clip of one person at a desk (900 frames, 10 frames a second nominal) and two empty rooms; no second person and no props. The old dumps keep no frame times, so "30 frames a second" relabels the same frames. False-cover frames on the clip, before and after: 887 and 27 (10 fps), 887 and 67 (30), 887 and 19 (6), 885 and 15 (5), 442 and 9 (every second frame), 0 and 0 (every third). The rooms are unchanged (278 and 100: long false tracks, left alone here). Seeded 3-second losses of the real face beside a persistent false track, bare frames before and after: 365 and 476 (10 fps; 11 of 800 starts worse, by at most 12 frames in one start), 522 and 729 (30), 219 and 225 (6), 197 and 197 (5), 101 and 114 (every second frame), 46 and 60 (every third). In every extra bare frame, the face had been covered before only by a region left by a track that was never confirmed; no region of a confirmed face was removed. The freeze's eligible frames at this rule: 15 before and 823 after on the clip, with no reference face bare in any of them; in the seeded losses 581 and 700, of which 350 show the face bare before and after. The implementation against a reference of this rule, frame by frame on the product tracker's stream (the development tool `track_replay`): the policy's output, every region and every track's confirmation equal on all of the above, on 3,757 seeded-loss runs (343,620 frames) and on 41 openly licensed clips (39,895 frames, 104,870 regions); on those 41 clips frames with a remembered region went from 36.6 % to 23.8 %, remembered region-seconds from 1,674 to 686, and no detection of score 0.3 or more had its centre outside every region before or after; every removed region that was looked at (22 frames) sat on something that is not a face or where a face had been. There is no ground truth for those clips. New recordings of the maintainer (a second person passing; props; faces labelled by hand): PENDING; the approval is asked with their figures. Not covered by any recording: tracker errors, refused frames and generation changes, which rest on the unit tests and the tracker-error scenario.

**Precedents, and what is Garim's own.** Three detections: SORT `min_hits` 3 (abewley/sort@2236dff `sort.py` L200, L245), OC-SORT 3 (noahcao/OC_SORT@8462e7e `ocsort.py` L321), DeepSORT `n_init` 3 (nwojke/deep_sort@f08cf1d `tracker.py` L40). A span in time: Frigate confirms after max(fps/2, 2) frames of its detect rate (blakeblackshear/frigate@a0394c1 `config/config.py` L1233), Intel SceneScape after 1.0 s (vendor documentation; source not read). One miss bridged: Norfair's leaky counter (tryolabs/norfair@e517b42 `tracker.py` L498, L543, L628), through which Frigate confirms; SORT, OC-SORT, DeepSORT and ByteTrack are strict. Kept once set: Norfair `tracker.py` L630-631. Garim's own, with no precedent: gating what is remembered rather than what is reported; "two misses in a row", which is not rate-free; the value 0.3 s; and passing confirmation from a remembered face to the track whose detection ends it, which none of SORT, OC-SORT, DeepSORT, ByteTrack, Norfair or Frigate does. It exists because a remembered face that is detected again comes back as a new record, often under a new id, and without it one detection of the user's own lost face would erase its memory: seeded bare frames with / without inheritance, 476 / 686 at 10 fps, 729 / 3,268 at 30, 225 / 298 at 6, 197 / 254 at 5, 114 / 176 at every second frame, 60 / 95 at every third. The closest is narrower: ByteTrack re-activates a lost track matched again inside its buffer, by box overlap (ifzhang/ByteTrack@d1bf019 `byte_tracker.py` L204-220), and DeepSORT matches confirmed tracks up to `max_age` by appearance (`tracker.py` L96-115). Garim departs from both: past the buffer with no time limit, by any overlap with a region 3.2 times the box, to another track id, and by position only. It uses position only, never appearance: no re-identification.

**On the maintainer's own recordings (2026-12-05).** Five clips of the maintainer at their desk, on the product's detector, tracker and policy, this rule against the rule before, frame by frame (in scratch; nothing of them is in the repository): sitting, a hand over the face, turned away, leaving and re-entering (45 s); slow head turns and talking (50 s); 2 to 3 m from the camera (50 s); a printed box with drawn faces held and moved in view (50 s); the first again in dim light (45 s). No second person. In no frame of any clip was a face bare under this rule that the rule before covered. Regions the rule before covered and this rule does not: 17.5 s in the first clip (printed text on a box on a shelf 16.6 s; the back of the head 0.5 s and a second box behind both hands 0.4 s, each with another region still on the head or face), none in the second and third, 32.0 s in the fourth (drawn faces on the box or where the box had been 27.2 s; print and a jacket 4.8 s), 0.2 s in the fifth. Hand over the face, turned away, leaving and re-entering: the output was the same on every frame under both rules, and the face was covered from the first frame it was visible again. Cost 7 was seen with a real prop: on the box, the confirmation passed from detection to detection and regions on print were remembered for up to 24 s, to the end of the clip; the rule before covered the same regions; regions held or remembered on things other than the real face fell from 1,626 to 1,306 region-frames. Cost 8's case needs a second person and was not in these clips.

**Approval.** Approved by the maintainer on 2026-12-05: "다 승인" ("all approved"), in answer to the coordinator's list of what awaited them, whose first item read: "#375의 승인 여부: 찍으신 영상에서 #375 때문에 드러난 얼굴은 0프레임이었습니다" ("whether #375 is approved: in the clips you recorded, no frame showed a face bare because of #375").

## Amendment (proposed and approved by the maintainer on 2026-12-05): the health-mask style, the standing picture and the blur of one face

This amendment changes what "covered" means under one cover style and lets the output stand on an earlier frame, so it needed the maintainer's explicit approval (`privacy-invariants.md`). The line "Approval" at its end quotes it. It is built from that approval on, and it reaches users only when the health-mask style is switched on ("More information"). The rules in it are the maintainer's own, given on 2026-12-04 and 2026-12-05 in conversation; this text writes them down with what they cost. The mask itself (its shape, its asset and how it is drawn) has its own ADR, not yet written; the landmark model and the head pose are ADR-0024.

**Context.** The style 마스크 becomes a health mask over nose, mouth and chin, drawn on landmarks, with the eyes left uncovered, though the mask's upper edge can cover the inner corners of the eyes, more often at a raised chin (ADR-0025). A mask drawn on wrong landmarks would leave the mouth or nose showing. This ADR as it stands knows one way to cover a found face (a region drawn over) and one held frame (the face-lost setting "the last covered frame held still"). The mask style needs to say what is sent when a mask cannot be trusted.

**The maintainer's rules.**
1. A face without a trusted mask is always covered by a blur over that face. This style never blurs the whole frame for a face that is found, and a found face is never sent bare.
2. The picture stands at an earlier frame instead, only for a face that was wearing a mask a moment ago: at most 60 seconds when it is the only masked face, at most 1 second when there are others; after that the picture is live again with that face blurred. A second person whose mask fits while the picture stands is one of the "others". [Changed 2026-12-06: the bound for a lone masked face is 11 seconds, not 60; see "Changed on 2026-12-06" below.]
3. "The same face" only across a brief loss (the grace period). A face found later is a new face, blurred until its mask fits.
4. The picture may stand on any frame in which every face was masked or blurred.
5. At most two faces wear a mask; every other face is blurred where it is.
6. A face that is NOT found follows the face-lost setting, as in every style.
7. The blur of one face is as strong as the whole-frame strong blur at least, and stronger for a larger face (it scales with the face's region).
8. A masked face that was refused once must be ready to START again before it is masked again (a stricter test than the one that keeps a mask on, so that a face at a threshold does not flip between mask and still); until then the picture stands to its bound as in rule 2, and then that face is blurred. A face seen for the first time must meet the stricter test too.
9. A frame kept before an output-side event (a send error, a detector restart, a stop, a start) may be shown by a later stand, as the face-lost setting's kept frame may today.

**Decision.** Under the style 마스크 the policy plans, for every processed frame:
- **As today** when there is a Neutral cause (start-up, a new capture generation, an error, time going back, a refused frame's window, no region inside the frame), when nobody is in the picture, and when no face is detected or held (the face-lost setting).
- **Live** otherwise: every trusted face masked, every other face (untrusted, not yet confirmed, beyond the two, held, remembered) blurred over its cover region. Blur is drawn before masks, and reads the camera frame only.
- **Stand** instead of live while a face that was shown masked in the last live frame is not trusted now (detected and untrusted, or briefly lost), for at most the bound of rule 2 counted from the last live frame; and for at least 0.3 seconds once it has begun, within that bound. The policy asks for the stand; the picture that stands is the last frame composed live, of the same capture generation, in which that face was masked, and never one older than 60 seconds. With no such frame at hand the live plan is drawn instead, and the picture does not return to an older still afterwards. [Since 2026-12-06 a stand is asked for at most 11 seconds after the last live frame for a lone masked face; the 60 seconds here are the ceiling the frame cover itself enforces.]
A face drawn blurred after wearing a mask stays blurred for at least 0.3 seconds. An error is unchanged: any error on the hot path, a failed run of the landmark model included, sends the neutral frame at once (a landmark model that cannot be loaded at all is not this case: see "Decided on 2026-12-05" below); after it the policy has forgotten which faces were shown masked, so it asks for no still from before the error. The output loop never sends a standing picture again when it is late, and never later than the output limit.
"Trusted" belongs to the mask's own ADR: a mask placed from this frame's landmarks that passes a check against the detector's own points (the gate's values of the paragraph "The mask-ready gate's values" below: the detector's score, a pose, the size floor, the mean distance between the detector's five points and the landmarks' matching points within a bound, and the head's turn within a bound; and the detector's nose and mouth-corner points each in a pixel the mask covers fully; the eyes are not checked, by the maintainer's word of 2026-12-07), on a face the pose could be computed for (ADR-0024: at least 12 pixels between the eye corners).

**What this changes in the rules (each sentence approved with this text; entered in `CLAUDE.md` and `privacy-invariants.md` with it, their wording to be reviewed by the maintainer).**
- CLAUDE.md invariant 1 and `privacy-invariants.md`, `Covered`: under the style 마스크 a found face is covered by its mask (nose and mouth, and the chin down to the mask's lower edge, which may leave the chin's lower end uncovered; the eyes are left uncovered, though the mask's upper edge can cover the inner corners of the eyes, more often at a raised chin) (ADR-0025), or by a blur over its region, or the picture stands on a frame in which it was masked or blurred.
- `Holding` under this style: the enlarged region of a briefly lost face is blurred, not filled; or the picture stands.
- A new paragraph beside the freeze's, "the standing picture": its cause (a mask that cannot be trusted), which frame may stand (rule 4: one that was DRAWN with every face masked or blurred; it may never have been sent), its bounds (60 seconds; 1 second with other masked faces; never across capture generations), that the kept frame exists under every face-lost setting while this style is chosen, kept in memory only and never logged or written. [Changed 2026-12-06: the first bound is 11 seconds, and the rule file's paragraph says so: asked whether its sentence may be changed to the new value, the maintainer answered "응 고쳐도 됨" (2026-12-06).]
- The Neutral paragraph's sentence on what may be sent again names the standing picture beside the freeze's kept frame: neither is sent again, nor late beyond the output limit.
- The review checklist's first item names the standing picture with the held frame, and says "drawn covered" where it says "sent covered".
- "No recognition, no templates": the hold keeps, per tracked face, which mask slot it has, since when it was shown masked, when it was last tried and whether it was refused; bits and times, no geometry, cleared with every Neutral cause.

**What this costs.**
1. One masked person whose mask cannot be trusted for long (a head held in profile): the picture stands up to 60 s, then is live with a blur over that face until the mask fits. A user whose mask fits only now and then can spend most of a call as a still. [Changed 2026-12-06: up to 11 s. What a user sees: someone who looks at a second monitor for a minute had a frozen masked picture of themselves facing the camera for 60 seconds, mouth still while they talk, and then a live picture with the face blurred; now the picture is frozen for 11 seconds and live with the face blurred for the rest. The mask returns only after the dwell and the stricter readiness, and each return followed by another turn starts a new stand of up to 11 seconds.]
2. With other masked faces: at most 1 s of still, then the blur.
3. A face not yet masked (the first moments of a call; a newcomer; a face found again after more than the grace period; a third face; a false detection) is blurred where it is. The blur covers the whole face region, eyes included.
4. A standing picture shows nothing that happened after it. A face the detector missed in that frame stays as it was for up to 60 s; a remembered region in it is where a face was. [Changed 2026-12-06: for up to 11 s by capture time while the picture stands for a lone masked face. Not changed: under the setting "the last covered frame held still" the same kept frame can go on being sent while no face is found, for up to that setting's own 60 seconds whatever the number of faces; and the frame cover accepts a kept frame up to 60 seconds old for a stand as a second check behind the policy's 11. Both are measured before the hold is switched on. [2026-12-09: measured with the mask that ships and the real pipeline (the replay tool; 60 valid runs, 48,233 frames sent, 277 stands): the longest stand 10,956 ms; the oldest kept frame stood on 11,028 ms at the moment of its send (about 11.0 s older than the frame whose plan stood on it, plus about 30 ms of processing), far under the frame cover's 60 seconds. Whether "at most 11 seconds" is of capture time, as the policy counts it, or to the send is put to the maintainer that day.]]
5. A printed or on-screen face that takes a mask counts as a masked face: the user's stand is then 1 s, and such a face becoming trusted for one frame ends a longer stand at once. Garim cannot tell it from a person without recognition, which it does not do.
6. With three or more people whose masks fit, a mask can pass to another person (after a blur; after an error).
7. A wrong mask that passes the trust checks is sent, and may be in the still (the floor is stated in the mask's own ADR).
8. Trust that flickers faster than 0.3 s makes the picture update a few times a second while it lasts.
9. Under the face-lost setting "the last covered frame held still" with this style, the solid cover is sent more often than with other styles (the kept frame must also meet that setting's own rule).
10. A lone face the detector no longer finds, half a second after its last detection, follows the face-lost setting; under "show as is" it is shown as is, as today.
11. A Neutral cause inside a stand ends it: the next frames are live (masked or blurred), not the earlier still.
12. At most two faces wear a mask, one per mask slot, and each slot's face gets its landmark run in every frame (corrected on 2026-12-05; an earlier wording said one run per frame; wording to be reviewed by the maintainer). A third face waits, blurred, until a slot is free; among waiting faces the one tried longest ago is tried next.
13. After the tracker gives a face a new id, that face is blurred for the blur dwell (0.3 s) even where the mask would fit.
14. The blur of one face scales with the face (sigma at least 0.15 x the region's longer side, never below the whole-frame strong blur's; maintainer, 2026-12-04). At a frame edge the blur follows the part of the face's box inside the picture: the detector's box is clipped to the frame when it is decoded, and the region is clipped to the frame. Its target sigma is never below the floor; across a frame edge the blur reached is about 0.6 of the target, as the whole-frame blur. So a face cut by the frame is blurred for the part of its box in view, not for its own size: one cut at the top or bottom for about 0.15 x its width, and one in a corner with both sides cut for what is in view (a face whose box would be 600 pixels with a 150-pixel corner in view at 720p: the floor, sigma 45 pixels, where its own size would give 90). Whether to keep the detector's box beyond the frame is not decided (#396). (This paragraph was corrected on 2026-12-05 after the code was read again; wording to be reviewed by the maintainer.)
15. Under the face-lost setting "the last covered frame held still" WITH the mask style, a live frame with a held or remembered region replaces an earlier all-detected kept frame, so a later freeze may send the solid cover.
16. During a stall of the detector, a pair that asked to stand and was drawn live goes neutral at the output limit instead of being sent late for up to one second.
17. A frame kept before an output-side event (send error, failed resend, detector restart, stop, start, a Neutral plan) may be shown by a later stand, as today's freeze may [DECIDED by the maintainer, 2026-12-05: "보여도 됨": kept as it is].
18. The kept frame is one that was DRAWN covered; it may never have been sent (refused as late after its draw). Rule text: `privacy-invariants.md` checklist item 1 "sent covered" -> "drawn covered"; the Neutral paragraph's sentence on the freeze's kept frame is extended to a stood frame.
19. The window's strip appears after one second of standing or blurring and stays one second after; for up to that second its sentence may describe what has just ended. No new row, no new tray glyph: the badge stays "Face covered".
20. A masked face that is refused once must meet the stricter readiness ("ready to start": for size, the upper eye distance) before it is masked again; until then it is blurred. [DECIDED by the maintainer, 2026-12-05: "멈춤": the picture first stands to its bound (up to 60 s when it is the only masked face), then the face is blurred.] [Changed 2026-12-06: up to 11 s when it is the only masked face; set by the coordinator under the maintainer's "다"; see "Changed on 2026-12-06" below.] A new face must meet the stricter readiness too. A face under 12 px between the eyes is never masked (about 3.1 m at 720p, 1.5 m at 360p for keeping a mask; about 2.7 m and 1.3 m for starting one).

21. Found when it was built (2026-12-05; wording to be reviewed by the maintainer): each blurred face costs about one more read of the frame (measured on an Apple M1 under load, 720p: 0.8 ms for a far face, 1.4 ms for a typical one, 3.7 ms for one that fills the picture; 15 ms for eight large overlapping regions). Nothing bounds the number of blurred regions in a frame; on a slow machine with several large held regions the picture updates less often, by the rule for late frames.

**Seen on the maintainer's own recordings (2026-12-05; a prototype of the rules above on five clips, in scratch, nothing of them in the repository).** No frame showed a bare face: every refusal stood or blurred. A clip of slow head turns (50 seconds): masked live 21.2 s, standing 22.3 s (two stills of 8.8 and 6.3 seconds while the head was turned aside, and nine stills of 0.3 to 1.3 seconds with single live frames between them while looking down), blurred 0.6 s, no face found 5.9 s. Sitting, a hand over the face, turned away, leaving and returning (45 s): masked 32.1 s, standing 8.4 s, blurred 1.6 s. At 2 to 3 metres (50 s): masked 42.2 s, standing 4.8 s. A printed box with drawn faces in view (50 s): masked 35.3 s, standing 9.3 s in sixteen short stills. Of 2,400 frames looked at one by one, the trust check let 70 wrong masks through (35 a mask drawn on a hand held over the mouth; 16 on drawn faces; 8 with a box over the lower face; 8 with the chin up and the mask over the lower rim of the glasses; 3 others) and refused 17 good ones. A check on the detector's score removes the 16 on drawn faces at no cost; nothing in the design separates a hand over the mouth. The short stills in a row come from the trust check flipping on a near face and are to be removed in the mask-ready design (rule 8's stricter test applied to the check's own measures), before anything is switched on. [2026-12-09: judged met by the coordinator for what this sentence names: the mask-ready design has separate keep and start values (#423), and the maintainer's slow-turn clip, run again with the mask that ships and the real pipeline, shows one still under 1.3 s (586 ms) where it showed nine; the same clip now stands twice for about 10 s (the lone face turned away: the 11-second rule). Over all 60 runs 208 of 277 stands were under 1 s; their rate per minute by clip group is being tabled for the maintainer.]

**Asked and decided (2026-12-05).** Whether a head turned aside should stand the picture for as long as it did on the recordings (6 to 9 seconds each time; up to 60 by rule 2), or a shorter bound for the lone masked face with a live blur after it, or landmarks on turned faces improved first: the maintainer, having seen the simulated output, chose to keep rule 2 as it is [changed 2026-12-06 for a lone masked face: 11 seconds, below] ("가").

**Changed on 2026-12-06: a lone masked face's picture stands for at most 11 seconds** (the wording of this paragraph is to be reviewed by the maintainer). *What was found.* Measured with `garim-core`'s own policy on recordings (the maintainer's, and 41 openly licensed clips of other people; in scratch, nothing of them in the repository): the frame a stand keeps is the last masked frame before trust lapsed, which is where a sliding fit is worst, so the kept frame can itself be a wrong mask, and it is then shown for the whole stand. On the other people's clips two kept frames were called bare by both lookers who saw the faces enlarged (a profile with the outline of the nose tip past the mask's edge; a head bowed forward with the mask on the brow) and covered by both who saw the whole frames; by the measurement's own rule they count as wrong. *Asked.* The maintainer was told this and asked how long the lone face's picture should stand: "가(60초 그대로) / 나(1초) / 다(그 사이의 값을 제가 측정으로 정함)", with a table of what bounds from 1 to 60 seconds keep on the other people's clips and the note that on their own recordings a short bound blurs a head turned aside. They answered "다" (2026-12-06). *Measured* (the policy built with only this bound changed; seconds):

| bound | other people's clips: a kept frame with a bare look is shown | the maintainer's ordinary recordings: stands cut by the bound | there: blur after a cut until the mask returns (median) |
| --- | --- | --- | --- |
| 1 | 1.97 | 10 | 8.67 |
| 3 | 5.07 | 3 | 6.86 |
| 5 | 7.07 | 2 | 4.84 |
| 10 | 12.07 | 0 | none |
| 11 | 13.07 | 0 | none |
| 20 and above | 20.57 (one stand is cut by its clip's end at 18.5; in use it lasts to the bound) | 0 | none |

On the other people's clips no stand that ended by itself was longer than 3.5 seconds; from 4 to 15 seconds the bound ends one stand only, the profile's. On the maintainer's ordinary recordings (240 seconds, 30 stands) every stand ends by itself within 10.08 seconds of its kept frame; the two longest are a head turned aside, in one recording of slow head turns. *The value, and whose call it is.* The coordinator's, under "다". It is not the maintainer's choice of 2026-12-05 ("가", 60 seconds), which was made before this was known and which they did not repeat when asked again; that choice is cited only as a preference they stated then on their recordings: a head turned aside for some seconds stood and was not blurred. A bound of 5 seconds would blur two such turns of one recording for about 5 seconds each; 11 seconds shows one wrong kept frame about 6 seconds longer. The other people's clips say nothing about the first (none has a long head turn) and the maintainer's recordings nothing about the second (none of their kept frames is wrong). A standing picture that gives way to a blurred face in the middle of an ordinary head turn was judged, without data on how often either happens, to be the more common case for someone alone at a desk, and a wrong kept frame the rarer and graver one; the graver is bounded at about a sixth of what it was, and the more common is not brought back. Someone who weighs the two the other way would choose 5 seconds. Eleven and not ten: the longest stand's last refused frame was 9.98 seconds after its kept frame in a recording of about ten frames a second, and trust returned at the next frame, 10.08; at thirty frames a second there are refused frames between, and a closed bound of 10 would cut the stand there; 11 is the next whole second above. *Precedent, and where it disagrees.* Jitsi Meet shows a participant's frozen last frame for 2.5 seconds (peer to peer) or 10 (through its bridge) and then their avatar (`TrackStreamingStatus.ts`, `LargeVideoManager.js`); that is for a lost network path, not for a pose. Trackers keep a lost track for 0.03 to 2.3 seconds (SORT, Norfair, ByteTrack, DeepSORT, OC-SORT) and face filters hold a result for 0.17 to 0.33 (OpenSeeFace, obs-detect), but they fall back to an uncovered face or drop a box, where Garim falls back to a blur. A study of frozen video (van Kester and others, SPIE 2011) scores a 3-second freeze at about 1.7 of 5 and has nothing beyond 3 seconds and nothing against a blur. No automatic hold of tens of seconds was found. Most of these point to a shorter hold than 11 seconds; Garim departs from them on the evidence of one recording, as said. *Limits.* The value rests on recordings of one person and on a mask-ready gate fitted on the same recordings; the measurement answered every frame at once and emulated the frame cover; it is measured again with the mask that ships and the real pipeline before the hold is switched on, and put to the maintainer again then with this table. [2026-12-09: measured again with the mask that ships, the longest stand on the maintainer's recordings was 10.19 s (they had been told 9.99) and on the other clips 4.03 s (told 3.53), inside the 11-second bound; put to the maintainer with the recommendation "keep 11 seconds" (the sheet named these lengths; this table was not in it); answered "전부 추천". The bound stays 11 seconds. (Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)] *Not changed:* 1 second with others; the least time a stand lasts and the dwell; the setting "the last covered frame held still" and its 60 seconds.

**Correction (2026-12-06, the same night; wording to be reviewed by the maintainer).** Of the 41 clips of other people, 33 were run at 1280x720, 4 padded unscaled into 1280x720, and 4 at 640x480 or 640x360: sizes the product refuses (it runs at 1280x720 only and never scales [as of 2026-12-06; since 2026-12-07 a camera mode of another size is fitted, ADR-0017]; issue #433), at which the detector saw the faces twice as large as it would in a 1280x720 frame. The profile clip is one of those four, so its kept frame and the seconds it stood (11.00 of the 13.07 in the table; 18.5 of the 20.57) are not a measurement of the product. Without the four clips the column "a kept frame with a bare look is shown" holds one kept frame, the bowed head's, for 2.07 seconds at every bound from 3 seconds up; replayed through the real pipeline (`replay_measure`) that stand measured 2.06 to 2.08 seconds, and the two long stands of the maintainer's recording 9.58 and 9.97 to 9.99 seconds, ending by themselves under the 11-second bound. So what remains measured is this: a kept frame can be a wrong mask (seen once, for 2 seconds), a kept frame is shown for its whole stand (by the policy's rule), and the maintainer's ordinary recordings need 10.08 seconds; how long a wrong kept frame was seen to stand on other people's clips is not known beyond those 2 seconds. The bound stays 11 seconds: the reason on the maintainer's side is unchanged, and the reason on the other side is the rule itself, not a measured length. The profile clip is measured again, padded into 1280x720, with the rest before the hold is switched on. [2026-12-09: judged met by the coordinator: the roadmap's entry of 2026-12-06 (evening) measured the eight smaller clips, the profile clip among them, padded unscaled into 1280x720 (longest stand 5.73 s) and withdrew the 18.5 s; the sent-frames look of 2026-12-08 covers the padded clips with the drawn mask (41 masked faces, two lookers). (Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)]


**Considered options (each was written out and attacked in the plan's eight rounds).**
- A substitute cover (a rigid mask, a box fill) when the mask cannot be trusted: rejected by the maintainer ("마스크 모양이 갑자기 바뀌면 ... 평판이 웃겨질 수 있어").
- The whole frame blurred when nothing can stand: first decided, then replaced by the blur of one face (it blurred an empty room for a poster, and a lone user after a colleague left).
- Per-face time bounds ("lapses"): rejected in review: stands could chain, could not end early, or returned to an old still; one bound from the last live frame replaced them.
- Counting every detection as a person for the 60 s / 1 s rule: rejected: a poster or a colleague who left made the lone user "several". [The rule is 11 s / 1 s since 2026-12-06.]
- Inheriting "wore a mask" across a long loss: rejected: a newcomer stepping into a departed user's place would have been shown an old still.
- A minimum number of consecutive trusted frames before resuming (SORT's `min_hits = 3`) instead of a minimum stand: measured: about the same flicker reduction with more time blurred.
Precedents (read at the source; `min-hold-precedents-2026-12-04.md`, `mask-hold-pipeline-study.md`): OBS's noise gate (hold 200 ms), WebRTC's VAD hangover (80-150 ms), Opus DTX (200 ms) hold a state against flicker; SORT hides a track until three consecutive hits; obs-backgroundremoval keeps its last mask on failure with no bound; FauxPause, Camo and OBS's virtual camera put a still into the call and resume by hand. None holds the safe state for a minimum time or bounds a still as here: the bounds are the maintainer's, the 0.3 s values Garim's own from measurement.

**Consequences.** Good: a mask never changes shape; a found face is never bare; one bound counted from the last live frame. Bad: the costs above; a blur of one face to build; a request and a flag carried through core, render and the app; the picture can stand for a minute. [Since 2026-12-06: for 11 seconds.]

**More information.** The closed plan and the three designs (core, render, app) with their red-team rounds are in the coordinator's notes and are summarised in the pull requests that implement them. Nothing here is switched on before the mask drawing exists and its own ADR is accepted: until then the app keeps today's 마스크 style.

**Decided on 2026-12-05, after the approval below, by the maintainer in one message** ("1. 승인 2. 가 3. 조명을 따라가는 방식 4. 나", answering the coordinator's numbered list; the wording of this paragraph is to be reviewed by them).
- *The trust check until the mask's outline exists* (item 1, "승인": approved). The check against the detector's own points was defined as an inside/outside test against the mask, which needs the mask's outline. Until the outline exists the check is the stand-in now written into the sentence on "Trusted" above. It is weaker than the inside/outside test: a mean of five distances can pass with one point far off (on the maintainer's recordings two frames with the mouth bare had the mean at 0.116 and 0.119 of the detector box's height, close above the bounds that were tried). The inside/outside test is added when the outline exists; nothing is switched on before that (see "More information").
- *How strict the stand-in is* (item 2, "가": the looser side). Asked to choose between more time masked with more wrong masks, and the reverse, on figures from one person's recordings (about 2,400 frames, 230 seconds): the looser gate masked 158 seconds live and let 56 wrong masks through (36 of them a hand over the mouth; one frame with the nose tip and the front of the mouth ahead of the mask); the stricter one masked about 148 seconds and let 42 through (29 hands; the same bare frame). The thresholds themselves are set by rule from a measurement with the product's own pose (slice S5, #406), and the result is reported beside these figures.
- *A landmark model that cannot be loaded* (item 4, "나"). "Any error on the hot path, the landmark model's included" is read as the error of a RUN (and of the frame on which a build fails): the neutral frame at once. While the landmark model does not exist at all (its file could not be loaded), no face can have a trusted mask, so by rule 1 every found face is blurred over its region, with no mask and no stand; the picture is not neutral for as long as the style is on. Costs stated before the choice: a landmarker that fails again after every rebuild gives one neutral frame, then blurred frames for the back-off, repeating (about six grey flashes a second for as long as it lasts); and the loop reports that it is running, so the window needs a fact of its own to say that masks are unavailable (owed before the style is switched on). *Added by the coordinator on 2026-12-05 under the maintainer's delegation of 2026-12-02, reported to them the same day (wording to be reviewed by them):* the repeating flashes are bounded, and the same bound covers a landmark run that keeps failing, which the choice above did not name and which was a neutral picture with no end. The landmark stage is closed for the life of the camera loop on the third counted failure of its run (an error of a run of any kind, a panic inside it or inside the check of its result that follows it (the mask-ready check is the last step of the stage's work on a frame, and a check that panics on some face would otherwise restart the loop on every frame), or a panic while the landmarker is being built, which would otherwise be rebuilt on every frame without end; a build that returns an error is not counted: it ends the stage at once, as a model that cannot be loaded); a failure is not counted, and the count starts again, when at least 30 seconds of capture time and at least 10 frames with a successful landmark run have passed since the landmarker was built or since the last failure. Each failing frame is still the neutral frame at once. After the stage is closed every found face is blurred, as when the model cannot be loaded, until the style is switched off and on or the camera starts again. Worst case: three neutral frames within about 0.4 seconds (or three neutral stretches as long as a rebuild when the run panics), then the blurred picture. Costs: three passing errors within 30 seconds (an out-of-memory error inside ONNX Runtime looks like any other) switch masks off for that camera session; so does one passing error while the landmark model is being built (a file busy for a moment, memory short for a moment at load), since any error of a build ends the stage at once (wording to be reviewed by the maintainer); the landmark stage no longer reports a failure state, so a missing model and a closed stage both read as healthy until the window has its own fact for them (owed before the style is switched on); each switch of the style off and on after a failed load reads and checks the model again. Precedents (read at the source by the UI lane): Chromium falls back to software rendering for the browser's life after its GPU process has crashed three times; Firefox counts a GPU process's loss only when it lived under 30 seconds or drew under 10 frames. The narrower rule (count only failures that ask for a rebuild) is the fallback if the maintainer objects.
- (Item 3 is the mask's light and belongs to the mask's own ADR.)

**The mask-ready gate's values (recorded on 2026-12-07, until the mask's own ADR exists; the wording of this paragraph is to be reviewed by the maintainer).** A mask may be KEPT on a face while: the detector's score is at least 0.6; the pose can be computed; the smaller of the detector's and the landmarks' eye distances is at least 16 pixels; the five-point error is at most 0.4845; the turn the pose reads against the camera's ray is at most 45 degrees. A mask may START when also: the detector's score is at least 0.84 (since 2026-12-08; the next paragraph); the pose's eye distance is at least 13.5 pixels, the smaller eye distance at least 17.94, the error at most 0.283 and the read turn at most 38.44 degrees. The size and error values came from the rules of slice S5's measurement (#406, #423) and the size floor from the maintainer's delegation of 2026-12-06. The two turn bounds were 55 and 48.44 until 2026-12-07 and were lowered on the maintainer's word of that day ("응", to the question whether both bounds should be lowered, after being told what follows): on two recorded people the mask was drawn short of the nose on deeply turned faces whose turn the pose misread; no value the product computes told those frames from good ones; and with the lower bounds no such frame was shown when both recordings were replayed through the whole pipeline at three detector delays, while with only the start bound lowered one case was still shown. The bound is on the turn the pose reads, not on the head's true turn: on six turntable recordings the pose read about 4 to 10 degrees high between 40 and 55 degrees, so a mask starts to about 32 to 35 degrees of true turn and is kept to about 36 to 41. What it costs: of the frames masked under the old bounds between 38 and 55 degrees of read turn, about half lose the mask (372 of 785 stay masked on ten recordings of people turning slowly towards profile), and a face that stays turned past the bound is blurred. What it leaves, accepted by the maintainer on 2026-12-07 ("멈춰도 괜찮아 얼마나 있다고"): on those two people some frames read at 39 to 44 degrees, and one at 28.9, have the nose uncovered by the mask while the gate still keeps a mask carried into them; such a frame is drawn so and may stand, for up to 11 seconds when that face is the only masked one and 1 second beside others. Under the face-lost setting "the last covered frame held still" such a frame can also be the frame that is held, for up to 60 seconds: a mask kept on a misread frame is drawn from that frame's own detection, so the frame counts as covered. The count is a lower bound (25 looked frames on the second person; the lookers of those sheets were lenient on a control). The class is not bounded by the read turn: one frame was misread at 28.9 degrees, below the start bound, and only one such frame under 38 degrees was looked at; that no mask STARTS on a misread frame was measured on these recordings, not shown in general. It was found on small camera faces, one of them enlarged 1.5 times as the macOS capture enlarges a camera with no mode at the output's size (ADR-0017). Ten other recordings with larger faces do not show it absent: there the masked faces reached only 33 to 46 degrees of true turn. That is a face found and not fully covered; the limit's acceptance and the mask it applies to are recorded in ADR-0025. The bounds are measured again when a recording of the maintainer turning slowly, near and at two metres, exists.

**The start score (2026-12-08; decided by the coordinator under the maintainer's delegation of 2026-12-06, to be reviewed by the maintainer).** With one score bound of 0.6 for keeping and starting, a mask started on detections that were not faces: a toy helmet, a deeply bowed head (0.601; one look saw only the crown, the other was unsure whether part of the face shows at the box's lower edge), and a dark shape behind a person in a call. Start scores of 0.60, 0.80, 0.82, 0.84, 0.86, 0.88 and 0.90 were replayed over 50 windows of recorded clips through the product (every run valid; one window replayed twice gave identical output): mask starts 215, 199, 197, 194, 186, 180, 168; helmet frames masked 116, 34, 0, 0, 0, 0, 0; stands 142, 137, 137, 135, 128, 121, 113; a later first mask in 0, 1, 1, 1, 3, 4 windows, and at 0.90 four windows are never masked. The non-face detections were looked at (the dark shape twice, by lookers who did not know each other's verdicts: both were fairly sure that no face is visible in it; the second: cannot tell, leaning to an object): the highest score at which each could have started a mask was 0.816 and 0.798 (the helmet in two windows), 0.601 (the bowed head) and 0.824 (the dark shape). The bound was taken by a rule fixed before those scores were measured: the lowest measured candidate at or above which none of them can start, with 0.86 and above excluded for their measured cost: 0.84. Had the dark shape been a face, the same rule would give 0.82; the choice between the two rests on that look. At 0.84 against 0.60: 445 fewer masked track-rows of 19117: about 357 fewer on the helmet and the bowed head, 138 fewer on the other tracks (the dark shape among them), and 50 more on two real faces of one call clip; the first mask comes 6 frames later in one window; one real face that was masked for 8 rows is no longer masked; at most four of 92 starts on detections wider than 120 pixels scored below 0.84 and wait; in one crowd clip the stands rise from 7 to 8; on 17 windows of clips outside the 50 nothing changed but the stands (42 to 36). A face that gets no mask is blurred or the picture stands; none is sent bare. What this bound does not fix: a mask that sits wrongly on a real face (the four labelled cases that remain are real faces with start scores of 0.829 to 0.947; in one call clip the masked rows of two such tracks rise from 161 to 211 at 0.84); that is the trust test's subject. Not measured: non-face objects beyond these; clips the project had not used before; faces narrower than 40 pixels; starts at 0.84 and above were not looked at again (they rest on an earlier lookers' pass); 16 of 185 starts had no score in the measurement's dump. Precedent: ByteTrack starts a track only above its continuation bound plus 0.1 (`yolox/tracker/byte_tracker.py` at d1bf0191adff, L154, L266), where Garim's margin is 0.24; YuNet's authors' default score for a face is 0.9 (OpenCV Zoo `models/face_detection_yunet/demo.py` at 48b10fa505ae, L41-42; OpenCV `modules/objdetect/include/opencv2/objdetect/face.hpp` at 89c97170c1df, L88), and 0.84 is below it; MediaPipe's two confidences are equal at 0.5 and decide when detection runs again, not what is drawn.

**Approval.** Approved by the maintainer on 2026-12-05. Asked what this amendment was ("389 첫번째 수정안은 뭔데"), they were given its content in plain words and answered "좋아" ("good"); asked whether that was the approval of this amendment, they answered: "응 389 맞아" ("yes, that is right for 389").

## Amendment (proposed and approved by the maintainer on 2026-12-13): covering can be switched off (비활성)

(Wording to be reviewed by the maintainer.)

**What was asked.** After using a test build with a background effect, the maintainer: "가리기 안쓰는 선택지도 필요할 것 같아. 배경만 지우고 싶을 수 있어서", the choice to be called 비활성; told in several messages on 2026-12-13 what the plan does, they answered "1. 승인" (the direction and the behaviour; the exact rule sentences go to them again with the pull request, and it merges on their word). Whether the choice is remembered across starts they left open until they have used it ("일단 앱좀 써보고 정하자"); until then it is not.

**The decision.** Covering is a switch of its own beside the style (`Covering`: on or off), a fourth choice under 가리는 방식 in the window. While it is off the policy answers `NotCovering` wherever it would not answer `Neutral`: no face is covered, and the camera picture is sent with the background effect, if one is chosen, exactly as a `NoPerson` frame is drawn. Every cause of `Neutral` (start-up, a device or resolution change, an error on the hot path, too many tracks) still gives the neutral frame. The window and the tray say for as long as it lasts that faces are not covered. It lasts until Garim quits; Garim never starts in it; nothing writes it to the settings file. This is the second case in which a bare face is sent on purpose (the first is "show as is" while a face is not found), and the third in which the camera picture passes uncovered (`NoPerson` has no face); like "show as is" it is the user's own choice, said in the status while it happens.

**It is a switch, not a style.** A fourth style would stop the landmark stage and drop the health-mask hold, so that every face began again from a blur at the switch back, and a style arm that draws nothing could send a covered plan bare when a frame planned under another style is drawn after the change. With a switch beside it the style always names a covering style. Inside precedent: `mask_hold` beside `style` in the render settings. Outside: OBS Studio keeps a filter's `enabled` apart from the filter's own settings (`libobs/obs.c`, at 2c85e92), and so does webcamoid for each effect (`StandAlone/src/videoeffects.cpp`, at 88e4f8f).

**The analysis goes on while covering is off.** What was unclear: whether the detector, the tracker and the policy's records run while nothing is covered, and what is sent right after the switch back. Read at source on 2026-12-13:
- OBS Studio (GPL-2.0-or-later; 2c85e921): a disabled filter is still ticked (`libobs/obs-source.c:1406-1479`) but neither rendered (`:2972-2976`) nor given frames (`:3391-3392`); whether its analysis stops is each plugin's own.
- obs-backgroundremoval (GPL-2.0; v1.1.5, 4b9a7ee6): the tick returns early when disabled (`src/background-filter.cpp:362-368`); after re-enabling, the mask from before the disable is drawn over the live picture until a new one exists (`:550-575`); its later code says it must not draw a frame from before it was hidden (`src/BackgroundRemoval/FilterContext.cpp:84-128`, at 0852775d).
- Jitsi Meet (Apache-2.0; c2261165): switching the virtual background off detaches the effect and switching on builds a new one (`react/features/virtual-background/actions.ts:88-105`); until it is ready the raw frame is written (`pipeline/InsertableStreamsPipeline.ts:200-202`); for mute and unmute it keeps the backend alive to avoid a window in which raw frames pass (`JitsiStreamBackgroundEffect.ts:267-274`).
- LiveKit track-processors (Apache-2.0; a67a4db1): the disabled mode keeps the segmenter loaded, skips the segmentation and enqueues the raw frame (`src/transformers/BackgroundTransformer.ts:172-181`); the first frame ever goes out raw (`:191-196`).

Three of them stop the analysis while the effect is off (OBS itself leaves that to each filter, and obs-backgroundremoval stops it), and right after re-enabling obs-backgroundremoval shows a stale mask and Jitsi the raw camera (LiveKit's cited lines send the raw frame while disabled and for the first frame ever): for an effect that is an extra, that is the gentle choice. For Garim a raw frame after the user asked for covering is the one thing that must not be sent, and a grey frame on the user's own click is a fault they see. So Garim keeps the detector, the tracker and the records running while covering is off, and the first frame planned after the switch back is covered. Ideas only; nothing is copied. (Repositories: https://github.com/obsproject/obs-studio, https://github.com/locaal-ai/obs-backgroundremoval, the jitsi/jitsi-meet and livekit/track-processors-js repositories on GitHub; the files and lines above are at the commits named.) The cost: "background only" is not cheaper than covering. Stopping the analysis would need a warm-up at the switch back during which the neutral frame is sent; it is not built.

**The switch back, exactly.**
- A frame planned without covering that is still on its way when the output has read "on" is not sent: the output looks at the setting before it draws such a frame and again after drawing, before the preview and the send. Nothing is sent in its place; the last frame sent, a bare one, stays on the virtual camera until the next frame planned with covering on is sent, or the neutral frame at the output limit. Only the frames already on their way can be skipped (one to three: the one being drawn, the one waiting, and the one the inference thread is still planning from the earlier settings).
- A frame sent without covering is never sent again after the change (the resend compares the whole settings).
- STATED LIMIT: when the change lands in the instant between the output's second look and its send, that one frame goes out bare.
- No kept frame is a bare one: "the last covered frame held still" and the standing picture keep only frames drawn covered, never a frame planned without covering; for "the last covered frame held still", a frame kept before covering was switched off may be shown again after the switch back within its own bound; a standing picture cannot reach back before the switch.
- Under the health-mask style every off frame tells the hold that no face is shown masked: at the switch back a face that passes the test for starting a mask (one of the at most two given landmarks in that frame) is masked in that first frame, and one that does not is blurred. No mask is trusted from before the off stretch and no picture stands on a frame from it.

[2026-12-21 (#874, b275c5dd): the same holds for "show as is". A pair planned to show the scene as is (`FaceNotFound` under "show as is") is not sent once the loop's face-lost setting is no longer "show as is", on every system: it is checked when the pair is taken and again before it is offered to the preview and published; nothing is sent in its place; the reader keeps the last frame it was sent, which may be a bare one, until the next frame (a pair's, or the neutral frame at the output limit). A pair that had passed the second check is sent (one frame). Such skips are counted as `skipped_as_is`, beside the covering switch's `skipped_not_covering`. On Windows the loop's setting also changes without the user while Garim's window does not count as shown (ADR-0012's bracket of 2026-12-21; `privacy-invariants.md`). Approved by the maintainer on 2026-12-21 with the limits of that change: "3. 한계승인, 둘 다 추천대로" and "2. 오케이". (Entered by the coordinator; wording to be reviewed by the maintainer.)]

**Remembering.** Read at source by the UI lane on 2026-12-13: remembered across starts: OBS (a filter's `enabled`, saved and restored), webcamoid (each effect's `enabled`), Zoom (its support article KB0060352: "Zoom will remember your preference"), Teams (its support text: the background persists "until you change it again"); not remembered: Linux-Fake-Background-Webcam (nothing changed while running is saved), and OBS's virtual camera at launch is a per-run flag. A warning that the picture is unfiltered was found in none. All are programs whose effect is an extra; none exists for the cover. Garim does not remember it for now, which is the maintainer's to change after using it; the warning in the window and the tray is Garim's own rule either way.

**In the code from this amendment on, and what is not.** The policy, the drawing and the output's two looks exist; nothing in the product sets the switch off until the window's control is built (a test reads the sources for it). Until the window has a row of its own, a `NotCovering` frame reads in the window and the tray as a bare face shown does (whose present words speak of a face not found: they are not reached, since nothing sets the switch), and nothing keeps the switch across a restart of the loop; both come with the control.

## Amendment, 2026-12-14: the whole-frame cover is black

**What was asked.** Looking at Settings, the maintainer renamed the option
"cover the whole frame" to 영상을 끄기 with the line "얼굴을 찾을 수 없으면
화면 통째로 검은색으로 바꿔요" (2026-12-14). Told that the cover was then
the chosen mask colour (white by default; under 모자이크 and 이모지 the
colour row is not even shown, so a user could not see which colour would be
sent) or one of the bundled pictures, and offered "change the behaviour:
always black, the sub-choice removed" or "wording only", they answered:
"검은색으로". Asked which black, the mask's swatch 블랙 being a dark grey
(26282b): "순수검정".

**What is decided.** The whole-frame solid cover is pure black, opaque
(00 00 00), whatever the mask's colour. The frame that "the last covered
frame held still" sends when it has no frame it may hold, or after its 60
seconds, is that same cover (this record's "the solid whole-frame cover",
reported as such), so it is black too, and the status stays true. The
neutral frame is another thing and stays mid-grey; the drivers' own
"not running" frames are grey as well, so a black frame is not confused
with them, and a later "not running" picture should not be black either.
The mask colour still colours the mask, the corner fallback of 모자이크 and
the background effect's backdrop when its picture cannot be drawn
(ADR-0028).

**Against an earlier reason.** The UI specification records why the option
had a picture choice: "a plain solid frame reads as a fault". The
maintainer chose against that reason: the option's new name says what the
frame is. A black frame is an ordinary thing for a camera to send: this
record already notes that a muted track gives black frames.

**In three changes.** This one: the renderer draws the two fills black
(the option's old name and its 단색 / 이미지 rows are still in the window
for a moment; no string promised the mask colour). Next: the window's
option gets its new name and line, the 이미지 choice and its rows go, a
stored choice of it is ignored and dropped at the next save, and the
status says 검은 화면; the rule files' sentence "a whole-frame cover (a
solid frame, or a picture …)" is narrowed to the solid black frame with
that change, when it becomes true. Last: the picture fill is deleted from
the policy's types.

**The window, with the second change (2026-12-14).** The option is 영상을
끄기 with the maintainer's line; its rows 가릴 화면 (단색 / 이미지) are gone,
and a stored choice of that fill is not read and is removed from the file
by name at the next save the user's own change causes (never at a start:
the precedents the UI lane read at source: VS Code, Firefox, OBS and KDE's
kconf_update retire a key by name with code written for it; Zed rewrites a
user's file only on the user's act). The status says 검은 화면. The rule
files say "a solid black frame" from this change on. Still in the code
until the third change: the policy's picture fill (`WholeFrameFill::Image`),
which nothing in the application can ask for any more, with the status row
and string that belong to it.

**The descriptions under the options (2026-12-14).** Each of the four
options has one, in the maintainer's own words. The one of "the last
covered frame held still" is their sentence alone ("그냥 내가 준것만 써"):
it does NOT state this record's "stated limit" (a face or part of one the
held frame did not cover stays visible; at most a minute, then the black
frame), and does not say that under the mask style the option usually ends
in the black frame. They were told both and kept the sentence. The limit
remains a fact of the design, stated here and in `privacy-invariants.md`;
no rule required the option's text to carry it. Do not put it back into
that line without their word.

**The third change (2026-12-14).** The policy's picture fill is deleted:
`FaceLostSetting::WholeFrameCover` carries nothing any more, the renderer's
whole-frame cover has one arm, and the status row and string for a picture
cover are gone. The whole-frame cover is the solid black frame by
construction. The bundled picture is still drawn by one path, the
background effect 이미지 (ADR-0028); tests that looked at the picture
through the cover now look through that effect with no matte, and the
golden image of the fitted picture matched without being regenerated.

## Amendment of 2026-12-20: a candidate first seen beside a confirmed face

This amendment lets a detected face go uncovered in stated cases, so it
needed the maintainer's explicit approval (`privacy-invariants.md`). The
line "Approval" at its end quotes it. (Entered by the coordinator on
2026-12-20; wording to be reviewed by the maintainer.)

**What was unclear, and why the rule exists.** A detection that is not a
face (a hand, an arm, a thing held up) got a blur box from its first
frame, and after that single detection the box was held and enlarged for
the grace period. A waved arm beside the user's masked face threw boxes
over and around the user. The maintainer reported boxes appearing when
the hands move fast (2026-12-18) and said that preventing false
detections and reducing flashes matters, because a screen that looks odd
also harms the user's dignity (2026-12-19: "오인식하는걸 막고 번쩍임을
줄이는게 중요해. 화면이 이상하게 보이는 것도 품위에 위해가 발생하는거니까").
By the purpose recorded on 2026-12-03 (`privacy-invariants.md`, "What the
cover is for"), a cover on something that is not a face is a failure as a
bare face is, and the two are weighed with both measured.

**The rule** (the candidate rule; every cover style).
- *Confirmed*, of a detected face in a frame: the tracker's confirmation
  as of that frame, or a confirmation inherited before that frame (the
  amendment of 2026-12-05). A *qualifying face*: detected in this frame,
  confirmed so, with a cover region inside the frame.
- *First of its track*: a record made from a detection of a track whose
  id is not in the policy's table of ids it has taken a detection from,
  on a frame that is neither inside a neutral window nor the first frame
  the policy takes after it was made anew or a new capture generation
  began. A record made from a prediction never is. The table holds at
  most 32 ids (the most tracks a frame reports); an id leaves it when the
  tracker no longer reports it, with the capture generation, and when the
  policy is made anew.
- *Q*: a record that is first of its track and not confirmed gets no
  region in the frame of that detection when a qualifying face is in the
  frame. A face with a trusted mask is confirmed and never withheld.
  Alone, or beside unconfirmed faces only, a first detection is covered
  at once and held as before.
- *P*: a record that is first of its track, not confirmed, and not
  detected in this frame gets no region ("released") in every frame in
  which a qualifying face is detected, or a confirmed record is held, with
  a region inside the frame, whose last detection is not older than its
  own; whether or not its one detection was covered. This is read again
  every frame: it is held again if that face's regions leave the frame. A
  released record does not make the frame `Holding`, keeps its record so
  that its track's predictions do not make it again, and is freed when its
  grace ends. From its track's next detection the record is an ordinary
  one: covered and held as before.
- *The freeze guard*: a frame in which a region was withheld, or a
  released record is alive, is never the frame of "the last covered frame
  held still". Under the health-mask style such a frame may still stand as
  the standing picture, and a late output loop may send it again within
  the hold bound (one second by its capture).

State kept: per record two bits (first of its track; released); in the
policy the table of at most 32 track ids; one bit on the frame's plan
read by the drawing (not to be frozen). No geometry.

**No bar on the standing picture, and why.** A bar (a frame with a
withheld or released candidate neither stands nor is kept) was built and
measured: it turned 2,091 rows that stand today into live rows (in 20 web
clips and two recordings; more than half only through the flag that the
stand rule of 2026-12-05 requires, "the picture does not return to an
older still afterwards"), raised box-seconds above today's and showed
three fully visible faces for a frame each. A bar without that flag would
let the picture jump back in time. So the standing picture is untouched
and what it shows is a stated cost; the freeze, whose exposure is 60
seconds, has its own guard.

**Measured** (the health-mask style, the face-lost setting whole-frame
blur unless said; replays in lockstep; two clips of an arm moved beside a
masked face, four recordings, 53 openly licensed web clips). Box-seconds,
before → with the rule: arm clips 42.15 → 11.87; four recordings 147.6 →
135.1; 53 web clips 2006.3 → 1887.8. Flashes added: 0. What the rule
withholds: 820 withheld detections in sent rows over the 59 clips; looked
at one by one: not a face 382, a reflection 133 (one clip), a picture or
screen 44, a real face partly visible 161, fully visible 31, not judged
for the clips' terms 69. Of the 192 real faces, 42 were the clip's main
person (13 fully visible, 29 partly). Other styles, on twelve clips: bare
rows added beside a face: mask 114, Mosaic 161, Emoji 161 (those styles
have no standing picture, so what the mask style's standing picture hid
is shown live there). Not measured: the real loop's rate (replays in
lockstep only); two people at the start; hours of use.

**The limits, in plain words.**
1. A real face first seen beside a confirmed, detected one is bare for
   its first frame: a second person entering, and the user's own face
   when it comes back under a new track beside something else that is
   confirmed, or sits down before a camera that already holds a confirmed
   picture or person. That frame can stay on screen up to one second if
   the output loop is late, and up to 11 seconds as the standing picture
   under 마스크.
2. If it is missed right after, it stays bare until it is detected again.
3. A face the tracker gives a new id each time is withheld once per id.
4. A face covered at its one detection and then missed loses its held
   cover the moment a confirmed face is detected (or is held since no
   earlier).
5. After a reset inside a capture generation, an unconfirmed track that
   had been lost (its record freed) and is detected again later, or whose
   only earlier detections fell on refused frames, counts as first
   although it was seen before.

On the safe side the rule's sentences overstate in four cases, where the
face is covered: a record begun by a prediction; a first detection in a
neutral window or on a first frame; a confirmed face whose region is
outside the frame (it does not qualify); a neighbour that inherits its
confirmation in that very frame.

**Two departures from what was measured.**
1. P is assigned again every frame; the measured form latched it. They
   differ only when the qualifying face's regions clip out of the frame.
   Reason: that is the rule as planned, and no output becomes `Neutral`
   where the measured form's was `Holding`.
2. A record made in a neutral window or on the first frame after a reset
   or a new generation is never first; in the measured form it was, and
   could be released after the window. Reason: nothing of such a frame
   was shown, and after a reset the table is empty while the tracker may
   still hold a confirmed track, so faces that were being covered would
   look new.

**Nothing in the product says when this happens.** No status line names
it; the help text gained one parenthesis (a face that appears beside one
already covered may show for a moment first).

**Considered options and precedent.** Showing a track before it is
confirmed: SORT (`min_hits` 3; abewley/sort@2236dff), ByteTrack (a new
track activates on its second match; ifzhang/ByteTrack@d1bf019) and
Norfair (`initialization_delay`; tryolabs/norfair v2.3.0, `tracker.py`
l.272-284, 505) report nothing of a tentative track; obs-detect with
tracking on (locaal-ai/obs-detect@a4f4928e, `src/sort/Sort.cpp`,
`src/detect-filter.cpp` l.431-433) and RTFace
(cmusatyalab/rtface@03a3b090, `rtface.py` l.141-188, 273-283) cover from
the first detection; deface (ORB-HD/deface@09b670db) has no tracker. They
disagree; Garim covers a lone first detection and follows the trackers'
second-match rule only beside a detected confirmed face. That conditional
form: no precedent found (searched the six projects' output steps for a
display or cover rule conditional on another track: grep for confirm,
tentative, min_hits and other tracks' use; RTFace's removal of a cover
when other faces are found and this one is not is the nearest, and is
about removal). Ending a hold early (P): RTFace removes at once in that
case; obs-detect holds 10 frames; Garim releases only the first record
of a track. The table's size is an existing constant (`MAX_FACES`).
Ideas only; nothing is copied.

**Earlier lines of this ADR that this amendment changes.** The Decision
Drivers' "the mask must not come off when the face is partly hidden or
briefly lost"; the outcome's "keeps the mask on through brief losses";
the table's rows "Mask (or the chosen cover) on every detected face" and
"Hold the mask at the predicted position and enlarge it"; the amendment
of 2026-12-05 on confirmed faces: "every detected face is covered in its
frame; a lost face is held and enlarged for the grace period" and "A face
that is not confirmed is covered while it is detected and held for the
grace period, as before"; the health-mask amendment: rule 1's "a found
face is never sent bare", rule 3's "A face found later is a new face,
blurred until its mask fits", rule 4's "any frame in which every face was
masked or blurred", the Decision's "every other face (untrusted, not yet
confirmed, …) blurred over its cover region", the rule texts "a found
face is covered by its mask …, or by a blur over its region, or the
picture stands", "the enlarged region of a briefly lost face is blurred"
and "DRAWN with every face masked or blurred", cost 3's "a newcomer … is
blurred where it is", cost 13's "that face is blurred for the blur
dwell", the Consequences' "a found face is never bare", the landmark
decision's "every found face is blurred over its region, with no mask
and no stand", and the start score's "A face that gets no mask is
blurred or the picture stands; none is sent bare"; the amendment of
2026-12-13: "This is the second case in which a bare face is sent on
purpose" (the candidate rule adds two cases by rule, which no status line
says), "the first frame planned after the switch back is covered", "keep
only frames drawn covered" (the standing picture may hold a withheld or
released candidate) and "one that does not is blurred". Every other line
of this ADR that says a found face is covered or blurred, or a lost one
held, is read with this exception and holds.

**Approval.** Approved by the maintainer on 2026-12-20. Asked alone
"이 한계 다섯 가지와 이 문장들(S1~S22, 도움말 포함)로 후보 규칙을 넣어도
됩니까?" ("may the candidate rule go in with these five limits and these
sentences (S1 to S22, the help text included)?"), they answered "응 넣어"
("yes, put it in").

## Amendment, 2026-12-20 (second): only a face that counts is covered

This amendment lets a detected face go uncovered in more cases than the
amendment before it, so it needs the maintainer's explicit approval
(`privacy-invariants.md`). The line "Approval" at its end records it.
(Entered by the coordinator on 2026-12-20; wording to be reviewed by
the maintainer.)

**The maintainer's words, in order (2026-12-20).**
1. "마스크 모드일 때, 얼굴 못찾으면 블러박스로 가리는 기능 그냥 없애자.
   얼굴이 잠깐 보이는거 허용하는걸로 하자." ("In the mask mode, let us
   just remove covering with a blur box when the face is not found; let
   us allow a face to show for a moment.")
2. "그래 추천대로 해보자" ("All right, let us try it as recommended.")
3. "측정은 따로 하지 말고 그냥 내가 직접 움직여보면서 확인할게" ("Do not
   measure it separately; I will check it myself by moving around.")
4. "그럼 하는김에 이모지 뿌리는 곳도 같은 기준 적용해줄래?" ("Then, while
   at it, will you apply the same standard where the emoji are put?")
5. "내 그림으로 가리기와 모자이크도 전부" ("Covering with my picture and
   the mosaic too, all of them.")

This amendment builds the part common to every style: a cover is drawn
only on a face that counts. The mask style's blur boxes (a lost face's,
and a found face's whose mask cannot be drawn) are a second change,
decided on its own; nothing here depends on it, and every sentence of
this ADR on the blur of a face that counts, on the standing picture's
bounds and on `Holding`'s blur stands as written.

**The rule** (every cover style).
- A face *counts* when its record is confirmed (the amendment of
  2026-12-05: a run of at least 0.3 seconds with three detections, or
  confirmation inherited from a remembered place or, by this amendment,
  from the region of a held confirmed face; the record's confirmation,
  so an inherited one counts although the tracker's own run has not
  confirmed the track), or when its record is *exempt*.
- *Inherited from a held face*: a detection that makes a new record in
  this frame, whose box meets the region of a confirmed face that is
  being held within its grace period, is made a confirmed record at
  once. Held means here that the confirmed face's own track is not
  detected in this frame: a new id beside a face that is detected in
  that frame does not inherit. Only a detection that makes a new record
  in this frame inherits (a reused id whose box is away from its record
  included): a face already in view that does not count does not. The
  held record is not ended by it: if its own track is detected again,
  both are covered; at its grace's end it becomes remembered, and is
  ended there when a detected box meets its region, as before.
  The reason: the tracker links detections by overlap with the last box
  and has no motion model, so a quick move gives the same face a new
  id, and without this the user's own face would be bare beside its own
  held cover. The test is place, as for remembered regions; the
  tracker's ids are not read as identity. It only adds cover: a second
  person whose face first appears inside a confirmed face's held region
  counts at once. The cover it adds can sit on a thing that is no face,
  and stay there once that thing is lost (cost 13). Precedent: the project's own inheritance by place for
  remembered regions (the amendment of 2026-12-05), extended to the
  grace period; the trackers read continue a recently lost track by
  association with its predicted or last box within their buffer (SORT,
  ByteTrack), the same idea done by the tracker rather than the policy.
  No outside source was read that confers confirmation by place across
  ids.
- *Exempt*: the policy's run has one flag, the exemption, open or
  closed. It opens at a start (the first frame, a new capture
  generation, the policy made anew) and again at a capture silence. It
  closes in a frame the policy takes in (one inside a neutral window
  included; a frame it refuses, such as one with too many faces, does
  not close it) in which a confirmed record is detected; a confirmed
  record that is only held or remembered does not close it. It closes on such
  a detection whether or not its region lies inside the frame, where the
  first amendment of this day asked of its qualifying face a region
  inside the frame. A record takes the flag's value when it is made and
  keeps it until it is freed; records that arrive in the closing frame
  are made before it closes, so they are exempt. A capture silence
  reopens the flag for records made after it; it does not make exempt a
  record made before it that survives it.
- A face that counts is covered, held, remembered and decided exactly as
  before this amendment.
- A face that does not count is treated as not in the picture: it gets
  no cover region when it is detected, no held region when it is
  missed, and it is not a found or held face for the decision of the
  frame. It is still tracked: it can become confirmed, and it is
  covered from that frame on; its record is freed at the end of its
  grace period, as before.
- *The freeze guard*: a frame drawn while a record that does not count
  is alive (detected in that frame, or missed and within its grace
  period) is never kept for "the last covered frame held still". An
  exempt record never bars a frame.

So from a start, and again from a capture silence, everything first
detected is covered as before until a confirmed face is detected; what first
appears after that is covered only once it is confirmed. [2026-12-27: only
what is first detected at a score of 0.45 or more; a detection under 0.45
that continues no reported track has no record and is not covered, at a
start too, until a detection of it reaches 0.45: the amendment of
2026-12-27 below.]

State kept: per record one bit (exempt); per run one flag (the
exemption); bits only, no geometry, cleared with the run. The
policy's records, confirmations and remembered places are kept across a
capture silence as before (the note of 2026-12-03); only the flag
reopens.

**A frame whose only faces do not count** is decided as a frame with no
face: the face-lost setting while the person signal does not say that
nobody is there, the scene as it is when it does (not reached in the
product today: the signal is `Unknown`), `NotCovering` with covering
off. The wait at a start keeps its condition: a frame is neutral for
that wait only while no face at all is detected or held [2026-12-27: and
no detection under 0.45 was left without a reported track in that frame:
the amendment of 2026-12-27], counting every
record whether or not it counts, where the first amendment of this day
left released records out; a frame in the wait whose only faces do not
count goes to the face-lost rows, never to the neutral frame, so that a
short capture silence with a surviving record that does not count
brings no grey frame. Every error and every refused frame still gives
the neutral frame; no path reaches the raw frame beyond `NoPerson` and
"show as is".

**What a viewer gets.**
1. A face that first appears after a confirmed face has been detected
   is not covered until it is confirmed: at least 0.3 seconds and three
   detections. Beside a covered face it is bare for that time. Alone in
   the picture (the earlier face gone) the frame is what Garim sends
   when no face is found: the face-lost setting (by default the whole
   frame blurred; "show as is" shows it), or the scene as it is when the
   person signal says nobody is there (not reached today).
2. Such a face that is detected only now and then never confirms (two
   misses in a row end a run) and stays so for as long as that lasts:
   bare beside a covered face; alone, the face-lost setting for the
   whole frame, where under the rule before it was covered at each
   detection and held between.
3. A face covered since a start under the exemption whose record lapses
   once (a gap longer than the 0.5-second grace period) after a
   confirmed face has been detected comes back not exempt: cost 1 or 2
   from then on. So does an exempt record that the policy freed and made
   again from the tracker's prediction after frames it did not take: it
   loses the exemption and its held region although the tracker still
   holds the track.
4. Until a confirmed face has been detected (at a start; after a capture
   silence) covers on things that are no face appear as before, and
   such a record stays covered while it is renewed within its grace
   period.
5. A place remembered for a confirmed face is no longer kept covered
   merely because a face that does not count is in view: the frame is
   decided as if that face were not there.
6. With a confirmed face detected, or held, wholly outside the frame
   and only a face that does not count inside it, the frame is the neutral one (no
   cover region lies in the frame), as it already is for that confirmed
   face alone.
7. After a tracker error (too many faces included) every track starts again
   unconfirmed while the exemption does not reopen: a face that moved
   off its held or remembered place during the half-second neutral
   window and has not confirmed by its end gets cost 1.
8. "The last covered frame held still": no frame is kept while a record
   that does not count is alive, so with a face-like thing detected now
   and then a lost face gets the solid cover and its status instead.
9. Under the mask style the standing picture may be a frame in which a
   face that did not count was bare, for up to its bound: up to 11
   seconds when one face is masked, with that second person in view,
   while the status says faces are covered, and after that person has
   since been confirmed and is covered live. It needs two people.
10. A late output loop may send such a frame again for up to one second
    (the rule of the amendment of 2026-12-03).
11. Alone, after a confirmed face has been detected, the user's own
    face is a new record that does not count when the tracker gives it
    a new id outside its held or remembered region: the first detection
    after its last one comes within the 0.5-second grace period and
    outside the held region's reach (a quick move, or a head turned
    away for 0.4 seconds while moving sideways), or a return away from
    the remembered place after the grace period. The held region of a
    still face is 3.2 times its box under the snug and generous
    margins and 4 times under the very generous one, so a new box of
    the same size meets it while its centre is within about 2.1 (2.5)
    box widths; a new id arises from about 0.54 box widths (overlap
    under 0.3). Until it confirms (at
    least 0.3 seconds), under mosaic, emoji and the other styles it is
    bare beside its own held cover while the status says faces are
    covered, or, after the grace period, the frame is the face-lost
    setting's (by default the whole frame blurred; "show as is" shows
    the face); under the mask style the picture may stand meanwhile.
    The rule before covered it from its first frame. Costs 1, 2 and 3
    can likewise fall on the user's own face. A held record that is
    exempt but not confirmed confers nothing: if something else (a
    poster) closed the exemption first, the user's own quick move is
    bare even inside its held region until its record confirms.
12. While a face that does not count is in view uncovered, the window
    and the tray go on saying that faces are covered. No row is added:
    the policy treats such a face as not there because it cannot tell a
    face from a thing that is none, so a row would light for a poster
    beside a covered user, and a warning that is mostly false teaches
    the user to ignore the true one ("show as is"); it would also need a
    new fact carried from the policy to the window's status.
13. A thing that is no face (a hand, a false detection) detected once
    inside a confirmed face's held region while that face is missed
    becomes a confirmed record at once; when it is lost it is
    remembered without a time limit, as any confirmed face, and its
    place stays covered while another face is in view, where the rule
    before forgot such a thing at the end of its grace period. Unlike
    inheritance from a remembered place, this adds a confirmed record
    instead of replacing one; the bound is the table of records, and
    with the table full the frame is neutral, as before.

**What this supersedes in the first amendment of this day.** Its *Q*
and *P*, "first of its track", the table of at most 32 track ids and
its limits 1 to 5 are removed: what they did is a subset of this rule
(a first detection beside a confirmed face is now bare until it is
confirmed, not for one frame; a released record is now any missed
record that does not count). Its state (two bits per record and the
table) is replaced by the bit and the flag above. Its paragraphs "On
the safe side" and "Two departures from what was measured" fall with Q
and P. Its freeze guard is kept and widened, from a withheld region or
a released record to any record that does not count. Its "No bar on the
standing picture" is kept, for its measured reason; but what it
measured was a candidate bare for one frame, and a face that does not
count is now bare in every frame until it is confirmed, or for as long
as it never is, so what the standing picture may show is wider than
what was measured there (cost 9). Its "Nothing in the product says when
this happens" holds and widens (cost 12); the help text's parenthesis
(a face that appears beside one already covered may show for a moment
first) understates this rule and is rewritten with the second change.

**Considered options and precedent** (read at source; ideas only,
nothing is copied).
- *Showing a tentative track.* The trackers hide it: SORT `min_hits` 3
  (abewley/sort@2236dff, `sort.py` L200, L245), DeepSORT `n_init` 3
  (nwojke/deep_sort@f08cf1d, `tracker.py` L40; `deep_sort_app.py` L195
  skips unconfirmed tracks), ByteTrack (a new track activates on its
  second match and only activated tracks are output;
  ifzhang/ByteTrack@d1bf019, `byte_tracker.py` L287), Norfair
  `initialization_delay` (tryolabs/norfair v2.3.0, `tracker.py`
  L272-283, L505; its docstring, L44-45, gives a flicker reason: objects
  "appearing and immediately dissapearing"). The overlay tools draw a
  detection at once: MediaPipe Face Landmarker (v0.10.21,
  `face_landmarker_graph.cc` L462-478: a face found again appears in
  that frame; its face effect, google-ai-edge/mediapipe@e9957c0b,
  `effect_renderer_calculator.cc` L57-61, draws nothing when no face is
  found), Streamlabs facemask-plugin
  (stream-labs/facemask-plugin@ac4808aa, `smll/DetectionResults.cpp`
  L192-200), blurcam (r3dg0d/blurcam@9a282f90, `src/tracking.cpp`
  L135-137), obs-detect (locaal-ai/obs-detect@a4f4928e,
  `src/detect-filter.cpp` l.431-433), RTFace
  (cmusatyalab/rtface@03a3b090, `rtface.py` l.141-188, 273-283). They
  disagree. deface's issue #8 (https://github.com/ORB-HD/deface/issues/8)
  names both costs, "a false positive just blinks in 1 frame" and "the
  face slips into 1 or 2 frames", and ranks the slip as the worse.
  Garim follows the trackers and takes the other order, on the
  maintainer's word (items 1 and 2 above). It departs from
  `reports/가림 캠 필터 공개코드 조사.md` l.359 ("가리기 시작은 빠르게":
  start covering quickly).
- *Keeping the first amendment's one-frame rule.* Superseded on the
  maintainer's words above: a face may show for a moment, by one
  standard under every style.
- *The exemption at a start, per record.* ByteTrack activates tracks
  born on the first frame at once (`byte_tracker.py` L53-54), each
  track by itself; Garim follows it. Not followed: SORT's exemption is run-wide by frame
  count (`sort.py` L245), so a track whose hit streak breaks after the
  first frames is no longer shown; Norfair has none; blurcam's opt-in
  fail-safe (`src/pipeline.cpp` L104-116; `include/blurcam/config.hpp`
  L15, L22) blacks out the whole frame with no time bound until two
  confirmed detection passes; MediaPipe starts bare. Ending the
  exemption at the first confirmed face detected, rather than at a frame
  count, is Garim's own: its start has no fixed frame at which a face is
  in view.
- *After a capture silence.* The sources read carry their tracking state
  across a stall, and none treats the resumption as a new start: Frigate
  (blakeblackshear/frigate@4389c9b0, `frigate/video/detect.py`
  L303-311), Norfair (v2.3.0, `tracker.py` L543, L628), SORT
  (`sort.py` L143, L219, L245, L249), ByteTrack (`byte_tracker.py`
  L160, L272), MediaPipe's face landmark graph
  (`mediapipe/modules/face_landmark/face_landmark_front_cpu.pbtxt`
  L238-247). DeepStream and OpenCV's tracking samples were not read.
  Garim keeps its records, confirmations and remembered places likewise.
  The reopening of the exemption is a different thing, with no outside
  precedent found (searched: Frigate's `detect.py` and `ffmpeg.py` for
  tracker, reset, restart; Norfair for `period`; SORT's and ByteTrack's
  ageing lines; MediaPipe's front graph for loopback, gate, time): it
  only keeps what the rule before sent after a silence, a face first
  seen after it covered at once, so that this amendment adds no grey or
  whole-frame-blur frame there. The alternative, no reopening, was
  considered and not taken for that reason.
- *A status row for a face that does not count.* The project's own
  precedent only (the first amendment of this day kept the rows as they
  were for its candidate); no outside precedent was read. Not added, for
  the reasons of cost 12.
- *The standing picture.* The project's own measurement in the first
  amendment of this day ("No bar on the standing picture, and why").
- *A new id for a face that is held* (the rule's "Inherited from a held
  face"). Not taken: curing it in the tracker (a looser association
  gate, or a motion model as SORT and ByteTrack have): the right place
  in the long run, but a larger change with its own measurement, not
  this one; inheriting also for an existing unconfirmed record: it would
  confirm a neighbour who was already in view; ending the held record
  and passing its confirmation to the new id: if the old track is only
  missed and is detected again, its face would have no record that
  counts. Searches behind "no outside source confers confirmation by
  place across ids": the trackers listed in the amendment of 2026-12-05
  (SORT, OC-SORT, DeepSORT, ByteTrack, Norfair, Frigate), read for
  association and re-identification; none confers confirmation by
  place.

**How it was judged.** No measurement over clips, on the maintainer's
word (item 3 above): the costs are read from the rule and pinned by
tests, not counted on recordings. The maintainer's live look: a release
host of this change's branch (0b4d71d2) was started for
them twice on 2026-12-21 (98 and 38 seconds, each ended by them; the
mask style and a background picture, their own settings); asked what
they saw, they answered "좋아 이 정도면 충분해". They did not say which of
the cases below they tried. The look asked of them included moving the
head quickly sideways and across the picture under the mosaic style, and
stepping out of view for two seconds and coming back on the other side
of the picture (cost 11); cost 9 needs two people.

**Earlier lines of this ADR that this amendment changes.** Every line
the first amendment of this day listed as changed by its exception is
now read with this rule in its place: "a found face", "every detected
face" and "every face" mean a face that counts, and a lost face is held
only if it counts. Among them: the table's row "Mask (or the chosen
cover) on every detected face"; the amendment of 2026-12-05 on confirmed
faces: "every detected face is covered in its frame" and "A face that is
not confirmed is covered while it is detected and held for the grace
period, as before" (now only while it is exempt), and its definition of
inheritance, "A detection that ends a confirmed remembered face (its
box meets that face's remembered region) passes the confirmation to its
own track" and "passing confirmation from a remembered face to the
track whose detection ends it" (now also from the region of a held
confirmed face, to a detection that makes a new record, without ending the
held face); the health-mask
amendment's rule 1 "a found face is never sent bare", rule 3 "A face
found later is a new face, blurred until its mask fits" (one that does
not count is bare until it counts), rule 4 "any frame in which every
face was masked or blurred" (every face that counted), cost 3's "a
newcomer … is blurred where it is" and the start score's "none is sent
bare"; the amendment of 2026-12-13: "This is the second case in which a
bare face is sent on purpose" and "the first frame planned after the
switch back is covered" (it covers every face that counts). In the first
amendment of this day: "The rule" (Q, P, "first of its track", the
table), "State kept", "The limits, in plain words" 1 to 5, "On the safe
side", "Two departures from what was measured", and in "Nothing in the
product says when this happens" the help text's "may show for a moment
first".

**Approval.** Explicit approval of the sentences of this amendment and
of the rule files' sentences that carry it is recorded here when given.
Asked on 2026-12-21, with the rule (which faces count; that every
other detection is treated as not in the picture, under every style)
and the costs in their own language (a face that appears later is not
covered until confirmed; one detected only now and then stays
uncovered; the window and the tray go on saying that faces are covered;
under the mask style the picture may stand on such a frame for up to
11 seconds; the user's own face can be such a face after a large move
or a return elsewhere; a thing detected inside a briefly lost face's
region may keep a cover), "이 규칙과 위의 비용으로 병합해도 됩니까?",
the maintainer answered: "응" (2026-12-21).

## Amendment, 2026-12-21: under the health-mask style a blur is drawn only until the hold's first mask

This amendment lets a face that counts go uncovered under the
health-mask style, on purpose, so it needs the maintainer's explicit
approval (`privacy-invariants.md`). The line "Approval" at its end
and the paragraph after it record it. (Entered by the coordinator on 2026-12-21; wording to be
reviewed by the maintainer.)

**The maintainer's words, in order.**
1. 2026-12-20: "마스크 모드일 때, 얼굴 못찾으면 블러박스로 가리는 기능
   그냥 없애자. 얼굴이 잠깐 보이는거 허용하는걸로 하자." ("In the mask
   mode, let us just remove covering with a blur box when the face is not
   found; let us allow a face to show for a moment.")
2. 2026-12-20: "놓친 얼굴 블러박스도 빼버리자 그냥. 블러박스 자체가
   불쾌한 것 같아." ("Let us just take out the lost face's blur box too.
   The blur box itself seems unpleasant.") Asked whether that meant no
   blur box at all under the mask style: "ㄴ". The coordinator told them
   how it read that answer (no blur box at all under the mask style),
   and they went on from that reading without correcting it; nothing
   more than that is claimed for it.
3. 2026-12-21, told that with no blur at all the user's face is wholly
   bare for about 0.3 seconds at every start, and asked to choose between
   no blur at all and a blur only until the first mask: "1. 라" (the
   first mask).
4. 2026-12-21: "임시빌드를 출근해서 내가 볼 수가 없어. 뭐가 바뀐거야?
   네가 측정가능하면 그걸로 갈음해" ("I cannot look at a test build at
   work. What changed? If you can measure it, let that stand in.")
5. 2026-12-21, asked where a face shown without its mask is said (the
   row too; the row and the tray; the preview's strip only): "ㄷ" (the
   strip only).
6. 2026-12-21, after the measurement, asked to choose between the rule
   as built (another person who has no mask is not covered) and keeping
   the blur on a detected face that has not worn a mask in this run
   (recommended by the coordinator and the UI lane): "라" (as built).

**Context.** The amendment of 2026-12-05 covers a face whose mask cannot
be trusted by a blur over its region, or lets the picture stand. The
second amendment of 2026-12-20 made every style cover only a face that
counts, and said that the mask style's blur boxes were a second change,
to be decided on its own. This is that change. The maintainer finds the
blur box unpleasant to look at; at a start, though, removing it shows
the user's own face bare until the first mask fits, so the blur stays
until then.

**The rule** (the health-mask style with the mask hold, while the
landmark model is available).
- Until the hold's first mask, nothing changes: a face that counts and
  has no trusted mask is blurred over its region, or the picture
  stands, as the amendment of 2026-12-05 says.
- The *first mask* is the first frame whose plan masks some face (a
  trusted mask planned and committed by the hold). It is the hold's
  bookkeeping: a mask planned, not a mask drawn or sent.
- From the frame after it, for as long as that hold lives, no blur is
  drawn over a face region. Every region the plan would blur is left
  as the frame is (the composite, with a background effect on), and a
  mask region whose mask the cover cannot draw is left as the frame is
  too. That is: the masked face itself when its mask cannot be trusted
  (the picture stands first, within its bounds; after the bound the
  face shows), or when the cover cannot draw a mask the policy trusted
  (shown at once, live, with no standing picture, for as long as that
  lasts); the enlarged region of a face that counts and
  is not detected in this frame, within its grace period; a remembered
  place of a face lost past its grace period; and a face detected now
  that counts and has no mask (one that has just come to count, until
  its mask is placed; a face beyond the two mask slots; a face too
  small or too turned for a pose), for as long as that lasts.
- The hold, and with it its first mask, is dropped by every Neutral
  cause (an error on the hot path, a dropped token, a neutral window,
  the start-up wait's neutral frame, covering switched off, a change to
  another style or with the hold off), by a capture silence, a reset of
  the policy and a new capture generation. The blur then returns until
  the next first mask.
- With the landmark model not available (it cannot be loaded, or its
  stage is closed) no mask is ever planned, so faces stay blurred, as
  "Decided on 2026-12-05" says. If it became unavailable inside a hold
  that already had its first mask, faces would be blurred while it is
  unavailable and the hold's bit would survive: from the first answered
  frame no blur is drawn again without a new first mask (the test
  `plan_without_model_after_the_first_mask_is_unmarked_and_the_next_answered_plan_is_marked`).
  The product reaches the unavailable state only through a Neutral
  cause or a reset, which drop the hold, as that test's comment says.
- Under 흐림 with no matte the whole frame is strongly blurred, and
  under 이미지 with no matte the picture alone is sent: a region left
  undrawn there shows no unblurred camera pixel (under 이미지 none at
  all) and the frame counts as covered.

**Kept frames.** A frame in which a region was left as the frame is
never kept for "the last covered frame held still". It may be kept for
the standing picture and stood on within that picture's bounds (11
seconds when the face whose mask lapsed is the only masked one, 1
second with others), so the standing picture can show a face that
counts without its mask. A live frame in which the cover could not
draw a planned mask is not kept at all, and no stand follows on an
earlier frame for it: that face shows at once (the policy, which
trusted the mask, asks for no stand), unless the picture already stands
for another face.

**What is said.** While such a frame is sent, the strip under the
picture in Garim's window says "A face isn't masked right now, so it
is showing" (a draft), once the condition has lasted one second, and
only while the window shows the picture. The main screen's row, its
badge and the tray do not change: they go on saying faces are covered.
The status records it as `published_unmasked`, and the log carries a
field `unmasked` (a bool).

**What stays.** Every other cover style; the hold switched off;
`Neutral` and every `Err` path (the neutral frame at once, as before);
"show as is"; 비활성; the start: no frame shows a face bare before a
first mask that the rule before would have blurred. The policy's
regions, outputs and stand requests are unchanged; it gains one bit per
hold and one per plan, and the renderer decides what is drawn from the
plan's bit.

**State kept.** Per hold one more bit (whether its first mask has been
planned), cleared with the hold; a bit on the plan (made with the
landmark model's answers after the first mask) and a bit on a kept
frame (a region was left undrawn in it). Bits only, no geometry, never
logged or written.

**What a viewer gets.**
1. After the first mask, another person who counts and has no mask (a
   face beyond the two slots, one whose mask does not pass its check)
   is shown as is, for as long as that lasts, while the row and the
   tray say faces are covered.
2. The user's own face whose mask cannot be trusted (a head turned
   aside, a hand): the picture stands first, up to 11 seconds alone or
   1 second beside another masked face; then the face shows without
   its mask until its mask passes the stricter start check again, and
   for at least the 0.3-second dwell after it lost its mask in a live
   frame.
3. A face that has just come to count (a newcomer, after the 0.3
   seconds of the second amendment of 2026-12-20) shows until its mask
   is placed.
4. A face that returns after no face was found. The hold and its first
   mask survive frames decided `FaceNotFound` and `NoPerson` (the test
   `the_bit_survives_no_person_and_face_not_found_frames`), and a face
   lost past its grace period loses its mask (its record is no longer
   shown masked and frees its slot). So when no face that counts was
   detected for longer than the grace period (0.5 seconds,
   `PolicyConfig::default` in `garim-core/src/signal.rs`), so none is held, and a face
   then returns (the user looked down or away, or stepped out; someone
   comes into a picture nobody was in), no blur is drawn and no picture
   stands: the face is left as the frame is until its mask passes the
   start check. While no face is found the output is the face-lost
   setting's (the strong blur of the whole frame by default) (under
   `NoPerson` the scene passes through with the background effect). Beside another face
   that counts the same happens with no face-lost frame between: the
   picture stands for at most the grace period, the remembered place is
   left as the frame (cost 13), and the face that returns shows until
   its mask passes the start check.
5. The standing picture can be a frame in which a face that counted
   was left without its mask; it is shown for up to its bound.
6. The first mask is a planned one: if the pair that carries it is
   dropped, or the cover cannot draw that mask, the next frame leaves
   the face as the frame although no mask was ever seen (two tests pin
   this).
7. A trusted mask the cover cannot draw (no pose; a mask covering no
   pixel fully) shows the face at once, with no standing picture,
   unless the picture already stands for another face, after the first
   mask; before this change it was blurred.
8. A change of the mask's shape or colour while the picture stands
   rebuilds the cover and ends the stand; the face then shows until its
   mask is placed (until now it was blurred). The hold, and its first
   mask, survive the change.
9. Nothing says this while Garim's window is closed, which is how
   Garim runs in a meeting, nor for a case shorter than one second.
   The strip appears once the condition has lasted one second, with
   gaps shorter than one second merged, and stays up to one second
   after the condition ends.
10. On Windows the rule that no bare face is sent by a setting while the
    window is not shown (#874) does not reach it: this is not a setting.
    This is a reading of #874's rule, "by a setting", not yet tried on
    Windows.
11. After an error, a camera reconnect, a capture silence or covering
    switched off and on, the blur box returns until the next first mask.
    A face lost and found again is not among these occasions (cost 4).
    Before a capture silence or a device change is known, and while a
    loop is late, the last sent frame, which may show a face left as the
    frame, can be sent again (on macOS and Windows; sending the last
    frame again is not built for Linux, issue #327) (for up to the capture timeout, or one
    second when late), under the invariant's rule on sending a frame
    again; after an error nothing is sent again.
12. With the landmark model not available faces stay blurred.
13. A held region or a remembered place left as the frame may hold a
    face, a picture of one, or nothing: by the look below, about a third
    of the time the user's own face, about a quarter nothing.
14. A plan of `Covered` or `Holding` with no region inside the frame is
    neutral and drops the hold: the blur returns until a mask.
15. How often a capture timeout drops the hold in ordinary use is not
    measured.

**Considered options and precedent** (read at source on 2026-12-20,
ideas only, nothing copied; the coordinator's note
`mask-style-no-blur-box-precedent-2026-12-20.md`).
- *No blur at all under the mask style* (the maintainer's first word,
  item 2). Not taken: at every start the user's face is wholly bare for
  about 0.3 seconds until its first mask (item 3).
- *Only the lost face's blur removed.* Not taken: a found face would
  still be blurred and the cover would switch between blur and nothing
  (item 2).
- *Keep the blur on a detected face that has not worn a mask in this
  run* (recommended). Not taken, on the maintainer's word (item 6): it
  needs a per-face bit in the policy's kept state and a new region
  kind, and keeps a blur box for newcomers and third faces.
- *What face overlays draw when the overlay cannot be placed.* Nothing:
  MediaPipe's face effect renderer (google-ai-edge/mediapipe@e9957c0b,
  `effect_renderer_calculator.cc` L57-61, the input frame copied out
  unchanged), ARCore's Augmented Faces sample
  (google-ar/arcore-android-sdk@a56a896d,
  `AugmentedFacesActivity.java` L301-305, draws only while tracking),
  the BytePlus Effects SDK's troubleshooting page (items 4 and 10),
  blurcam's default mode (r3dg0d/blurcam@9a282f90, `src/tracking.cpp`
  L141-159, `src/pipeline.cpp` L144), deface (ORB-HD/deface@09b670db,
  `deface.py` L161-163) and EgoBlur (facebookresearch/EgoBlur@28133e56,
  README L229-231: unblurred items are "expected"). Holding the overlay
  for a while: Streamlabs facemask-plugin (stream-labs/facemask-plugin
  @ac4808aa, `smll/DetectionResults.cpp` L26, L220-231: 30 detection
  results), OpenSeeFace (5 frames), obs-detect (10 frames, tracking
  on). A freeze as the user's choice: DeepFaceLive
  (iperov/DeepFaceLive@fc7b787b, `StreamOutput.py` L38-45). Apart from
  blurcam's opt-in fail-safe (a black box over the last known region or
  a black frame while tracking is uncertain; next item), no source
  read draws a substitute cover where the overlay cannot be placed:
  Garim's blur box was its own. Garim now follows the overlays, with
  its standing picture as its form of holding.
- *Covering at a start until the effect is first good.* blurcam's
  opt-in fail-safe (`src/pipeline.cpp` L104-116;
  `include/blurcam/config.hpp` L15, L22) blacks out the whole frame
  until two confirmed detection passes and does so again on any
  uncertain frame; it is off by default. It agrees with covering the
  start and disagrees with what follows: Garim does not cover again
  after its first mask within the same hold. MediaPipe starts bare;
  SORT and ByteTrack show the first frames' tracks at once. No source
  read covers only until a first good overlay and never again in the
  run: that shape is Garim's own, on the maintainer's word (item 3).
- *Which failure is worse.* deface's issue #8
  (https://github.com/ORB-HD/deface/issues/8) names flicker and a face
  that slips through, and ranks the slip as worse; blurcam's README
  (L10-12) warns "Never assume a missed face has been hidden" and keeps
  its over-cover off by default. Garim takes the appearance side under
  this style, as blurcam's default and the overlays do, and departs
  from deface's ranking, on the maintainer's word (items 1 and 2).
- This ADR's option "No fallback" was rejected because the mask would
  drop on every turn of the head. This amendment moves the mask style
  part of the way to it: a turned head still stands first.
- Searches: those listed in the note (deface's issues for frames,
  tracking, flicker; the clones above for lost, timeout, stale,
  confirm, min_hits, hold, failsafe; Lens Studio and Effect House for a
  lost face; ARKit's `isTracked`). No search aimed at "cover until the
  first good overlay" beyond these.

**How it was judged** (measured; the maintainer's item 4). 51 sample
clips, 2022.3 seconds, replayed through the real pipeline in lockstep
with this rule, the product's defaults (the mask style with its hold,
the first mask shape, face lost set to strong blur, no background).
The figures are of the direct count (at b0192c9b, from the
measurement tool's per-frame flag; all 51 runs usable). Those marked
"pass 1" come from an earlier pass that rebuilt the flag from the
plans (at bd35fe2f); it undercounted three clips and, corrected,
agrees with the direct count within three rows.
- No row was left as the frame before a first mask, and no blur box
  was drawn after one (the frame of the first mask itself is read from
  the plans). Four clips never had a first mask and stayed blurred
  throughout (one of extreme close-ups in which the landmark model
  found no face).
- A face region was left as the frame for 622.1 seconds (30.8 % of all
  time; 17,222 rows), 493.9 seconds of it live and 128.1 seconds in a
  standing picture, in 58 episodes: 2 under 0.3 seconds, 8 of 0.3 to 1
  second, 14 of 1 to 3 seconds, 34 over 3 seconds; the longest 40.5
  seconds. No table records how many people are in a clip; by clip
  set, of the 10 ordinary clips 8 had 0 seconds, and of the 41 web
  clips 13 had 80 to 99 % of the clip and 17 none (4 of these 17 never
  had a first mask).
- By cause, in rows (pass 1, corrected; a row can have several): a
  face beyond the slots or one that has just come to count, 8,872; a
  remembered place, 8,211; the face's own mask refused by its check,
  1,882; a held region, 998; no pose, 5 (3 of them a misreading of a
  pose that was there; at most 2).
- The picture stood for 161.5 seconds in 199 stands, the longest 5.4
  seconds; 133 of them stood on a frame kept with a region left as the
  frame, in 3,348 stood rows (pass 1, corrected; the direct count
  agrees on the 3,348 stood rows).
- Looked at by eye, 78 sampled frames from the 23 clips that had pass-1
  episodes and whose terms allow looking (two of them, 0.03 s each,
  only by pass 1's misreading), weighted over 456.7 s of pass 1's
  episodes before its correction (pass 1 then totalled 577.1 s; the
  direct count is 622.1 s) (5 clips not looked at for their
  no-derivatives or "internal measurement only" terms; they hold 136.6
  seconds, 22 % of the direct total), so the shares are approximate:
  of that time, about 34 % showed the user's own face
  without its mask, about 29 % another real person's face only, about
  13 % a picture, poster or reflection only, about 24 % no face at all.
  Of 46 remembered places judged, 28 showed no face (an upper bound for
  empty places), 11 a picture, 2 something that is not a face, 5 a
  person still there.
- Tables: the coordinator's notes, `first-mask-measure-2026-12-21/`
  (`summary2.tsv`, `episodes2.tsv`; pass 1 corrected in `summary.tsv`,
  the look in `look-tally.txt`).
- Limits: lockstep cannot measure late or re-sent frames; the look was
  by eye and without region coordinates; the stands were not compared
  with main's. Only the first mask shape was measured; the trust test
  refuses the second "about 1.7 times as often as the first (0.12 %
  against 0.07 %; about four times before)" (ADR-0025), so under it
  faces will be left as the frame more often. Some figures here were
  corrected after the maintainer's approval, which was given on the
  direct count (622.1 s, 30.8 %, 58 episodes), the single-speaker and
  several-people summary as first written, and the by-eye shares: the
  per-cause row counts, the count of stands on a frame kept with a
  region left (133) and the number of clips looked at (23) are the
  corrected ones.

**Earlier lines of this ADR that this amendment changes.** Each holds
until the hold's first mask, and while the landmark model is not
available; after the first mask "blurred" reads "left as the frame",
and "never bare" does not hold for a face whose mask is not drawn.
- The amendment of 2026-12-05: rule 1, "A face without a trusted mask
  is always covered by a blur over that face. … a found face is never
  sent bare."; rule 2, "after that the picture is live again with that
  face blurred"; rule 3, "A face found later is a new face, blurred
  until its mask fits"; rule 4, "The picture may stand on any frame in
  which every face was masked or blurred"; rule 5, "every other face is
  blurred where it is"; rule 8, "and then that face is blurred"; the
  Decision's "every other face (untrusted, not yet confirmed, beyond
  the two, held, remembered) blurred over its cover region" and "A face
  drawn blurred after wearing a mask stays blurred for at least 0.3
  seconds" (it gets no mask for at least 0.3 seconds); "What this
  changes in the rules": "or by a blur over its region", "the enlarged
  region of a briefly lost face is blurred, not filled" and "one that
  was DRAWN with every face masked or blurred"; costs 1 ("then is live
  with a blur over that face until the mask fits"), 2 ("then the
  blur"), 3, 12 ("A third face waits, blurred"), 13 ("that face is
  blurred for the blur dwell"), 19 (the strip also says a face is
  shown without its mask; still no row and no tray glyph) and 20
  ("until then it is blurred"; the decided "then the face is
  blurred"); the start score's "A face that gets no mask is blurred or
  the picture stands; none is sent bare"; the Consequences' "a found
  face is never bare".
- Cost 11 of that amendment stands: a Neutral cause drops the hold, so
  the frames after it are masked or blurred.
- The amendment of 2026-12-13: "No kept frame is a bare one" (the
  standing picture may keep a frame with a face left without its mask).
  Its "one that does not is blurred" at the switch back stands: covering
  off drops the hold.
- The second amendment of 2026-12-20: "every sentence of this ADR on
  the blur of a face that counts, on the standing picture's bounds and
  on `Holding`'s blur stands as written" (the bounds stand; the blur
  sentences are read as above).

**Approval.** Approved by the maintainer on 2026-12-21: asked "이 규칙과
위의 대가로 병합해도 됩니까?" with the rule, the costs then listed (see
the next paragraph) and the measurement in their own language: "1. 응" (the "1." numbers the answer
to the first of two questions asked together).

**The maintainer's words after that approval** (2026-12-21). The list
the maintainer was shown and approved with "1. 응" held ten costs:
those numbered here 1, 2, 3, 5, 6, 8, 9, 10 and 12, and the first
sentence of 11 (when the blur returns; its capture silence was not
named in the list). The rule paragraph shown with
that list also said that the place of a briefly lost face and a
remembered place are not covered, which is what cost 13 restates. The
red team of these sentences found costs 4 and 7 missing; they were put
to the maintainer apart and answered as below. Costs 14 and 15 and cost
11's sentence on a frame sent again were not put to the maintainer:
they describe existing behaviour that this rule meets (a plan left with
no region inside the frame; the unmeasured frequency of capture
timeouts; the invariant's existing rule on sending a frame again), add
no new kind of bare face, and were added by the coordinator for
completeness.
- Cost 4, a face that returns after no face was found. The coordinator
  first asked with a wrong figure: it said the face had to be gone
  "about 2 seconds"; the grace period is 0.5 seconds. On that figure
  the maintainer chose to blur a return: "① ㄱ". Told the true figure,
  and that the blur box would then come back at every look down or
  away of more than half a second, and asked again to choose between
  ㉠ blurring a return as a start is blurred (recommended by the
  coordinator and the UI lane), ㉢ blurring it only when nobody was in
  the picture, and ㉡ the rule as built ("돌아올 때 항상 얼굴이 잠깐
  보입니다"), they answered "ㄴ", read as ㉡ and told back.
- Cost 7, a trusted mask that cannot be drawn shows the face at once
  with no standing picture (recommended to accept): "② 응".
(Entered by the coordinator; wording to be reviewed by the maintainer.)

## Amendment, 2026-12-27: a detection under 0.45 is tracked without being reported (#38)

Status: decided by the maintainer on 2026-12-27 ("1. 2": the second of
three measured shapes, shown with its figures); wording to be reviewed
by them.

**What was wrong.** The detector admits a detection from a score of 0.3.
From a start, and from a capture silence, until a confirmed face is
detected, a record made then counts at once (the second amendment of
2026-12-20). So an object scoring 0.30 to 0.44 with nobody in view was
covered for a frame, held for the grace period and dropped, again and
again (20 times in 90 seconds on the installed 0.0.9; on another view
about 430 flips in 65 seconds), or was confirmed and covered for good.

**The rule.** In the tracker (`garim-vision`), with a start bar of 0.45:

- Every admitted detection (0.3 or more) is matched against every track
  the tracker holds, as before.
- A detection that matches no track and scores 0.45 or more makes a
  reported track at once, as before.
- A detection that matches no track and scores under 0.45 makes a
  tentative track: matched, held for the lost-track buffer and counted
  towards confirmation exactly as any track, but not reported: the
  policy does not see it, it has no record, no region and no id.
- When a detection scoring 0.45 or more matches a tentative track, the
  track is reported from that frame on, with its run and its
  confirmation as they stand: a face seen low for 0.3 seconds and three
  detections is confirmed in the frame in which it first reaches the
  bar. A reported track goes on being continued by any admitted
  detection.
- At most 32 tentative tracks; one more drops the one seen longest ago;
  they never cause an error and take no capacity from reported tracks.

So a face has a record only from its first detection scoring 0.45 or
more; a detection under 0.45 that continues no reported track is not a
detected face for the policy, inside the exemption too, for as long as
its detections stay under 0.45.

The tracker tells the policy one bit per frame: a detection under the
bar was not matched to a reported track. The policy keeps one capture
time per run (the latest such frame) and:

- *The freeze guard*: a frame drawn in such a frame, or within one grace
  period (0.5 seconds of capture time, inclusive) after it, is never kept
  for "the last covered frame held still". The time is kept through a
  capture silence, covering switched off and a change of style, and
  cleared with the run (a new capture generation, a reset).
- *The wait at a start*: such a frame ends the wait's neutral frame as a
  detected face that does not count does: it goes to the face-lost
  setting.

The standing picture is unchanged: such a detection may be bare in the
frame that stands, as a face that did not count may be.

**What a viewer gets.**
1. An object scoring under 0.45 is no longer covered. Over the sample
   clips non-face records covered fell from 76 to 45; the four reported
   scenes to none; the reported scene gives the neutral frame and then
   the face-lost setting, and never `Covered`.
2. A real face whose detections all score under 0.45 is not covered for
   as long as that lasts, at a start too, where before it was covered at
   once: alone, the frame is the face-lost setting's (the strong blur by
   default; bare under "show as is", as that setting says); beside a
   covered face it is bare. The ten ordinary clips lost no covered
   detection; the 41 hard clips lost 416 of 60,758 (0.68 %): 303 beside
   another covered face in 18 clips (245 of them partly inside some
   region; longest run 0.634 seconds), 74 alone (longest 0.467 seconds),
   39 in neutral frames.
3. A face that returns scoring under 0.45 where no reported track
   continues it takes no confirmation from a held or remembered place
   until a detection of it reaches 0.45.
4. An object that lingers under the bar and then reaches it once is
   reported, and if its low run confirmed it, covered at once and for as
   long as its track lives.
5. "The last covered frame held still" sends the solid cover in more
   frames: none is kept within half a second of a low detection.

**Considered.** The same bar with no tentative track (a run starts at
the first detection of 0.45 or more): 39 non-face records covered, but
482 lost detections beside a covered face, the longest run 0.934
seconds: every face that hovered low had to confirm anew. The tentative
shape with an exception for a held or remembered place: 65 non-face
records covered. Matching reported tracks before tentative ones, as
DeepSORT (@f08cf1d `tracker.py:105-125`), ByteTrack (@d1bf019
`byte_tracker.py:198-254`) and norfair (@e517b42 `tracker.py:215, 228`)
order theirs: 348 lost beside a covered face against 303 and no fewer
id changes on real faces (103 against 96; 102 before); Garim matches
all tracks in one pool, as SORT does and lets its `min_hits` gate only
the output (@2236dff `sort.py:232, 245`). A higher bar to start a track
than to continue one is ByteTrack's (`det_thresh`); continuing an
unreported track from low detections has no precedent among the four.
Score bars read: OpenCV's YuNet 0.9, MediaPipe 0.5, obs-detect 0.5,
libfacedetection and deface 0.2.

**State kept.** In the tracker, at most 32 tentative tracks: a box, a
score, times, a run count and the detector's five points of the last
detection until the next frame, with no id; dropped on its error, on a
new capture generation, after one second unseen, or as the one seen
longest ago. In the policy, one capture time per run. Never logged,
written or compared.

**Checked.** The landed tracker replayed over the 52 inputs gives
exactly the measured figures; the whole workspace's tests pass.
