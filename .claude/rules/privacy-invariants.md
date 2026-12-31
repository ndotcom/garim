# Product invariants (always loaded)

These expand CLAUDE.md's invariants into checkable statements. Any change
that weakens one needs an ADR and explicit user approval.

## Cover policy (ADR-0004)
- One state machine (`garim-core`) with states `Covered`, `Holding`,
  `FaceNotFound`, `NoPerson`, `NotCovering`, `Neutral`.
- `Covered`: under every style every face that counts is covered
  (under the health-mask style after the hold's first mask, a face
  whose mask is not drawn is not, below; maintainer, 2026-12-21;
  wording to be reviewed): a
  detected face whose record is confirmed (a run of at least 0.3 s with
  three detections, or confirmation inherited from a remembered place
  or, for a new record, from the region of a held confirmed face), or
  one whose record was made while the exemption was open: from a
  start (the first frame, a new capture generation, or the policy made
  anew), or from a capture silence, up to and including the frame in
  which a confirmed face is next detected (a confirmed face that is only
  held or remembered does not end it); a record keeps this from its
  making for as long as it lives, and a capture silence does not give
  it to a record made before it. A face has a record only from its
  first detection scoring 0.45 or more: a detection under 0.45 that
  continues no face with a record has none and does not count, inside
  the exemption too, for as long as its detections stay under 0.45;
  once a detection of it reaches 0.45 its earlier detections count
  towards its confirmation; wherever these rules speak of a face that
  does not count being bare in a frame (beside a covered face, in the
  standing picture, in a frame a late loop sends again), such a
  detection is one (ADR-0004's amendment of 2026-12-27;
  maintainer, 2026-12-27; wording to be reviewed). A detected face that
  does not count is treated as not in the picture: it gets no cover
  region, no held region when it is missed, and it is not a found or
  held face for the policy's decision, except that inside the start-up
  wait it ends the wait's neutral frame: the frame goes to the
  face-lost setting (a detection under 0.45 that continues no face
  with a record does the same, though it has no record; maintainer,
  2026-12-27; wording to be reviewed); it is still tracked, and is
  covered from the frame in which it comes to count. (ADR-0004's second
  amendment of 2026-12-20; maintainer, that day; wording to be reviewed
  by the maintainer.) Under the health-mask
  style (ADR-0004's amendment of 2026-12-05, approved that day) a found
  face that counts is covered by its mask (nose and mouth, and the chin down to the
  mask's lower edge, which may leave the chin's lower end uncovered; the
  eyes are left uncovered, though the mask's upper edge can cover the
  inner corners of the eyes, more often at a raised chin), or by a blur
  over its region, or the
  picture stands on a frame in which it was masked or blurred; this
  holds until the mask hold's first mask, and while the landmark model
  is not available. From the frame after the hold's first mask, for as
  long as that hold lives, no blur is drawn: a face that counts whose
  mask is not drawn is left as the frame is, or the picture stands
  (ADR-0004's amendment of 2026-12-21; maintainer, 2026-12-21; wording
  to be reviewed). Under
  the second mask shape, pixels inside the mask's outline can be left
  partly or wholly uncovered at a few poses, measured at the poses of a
  sweep at 1280 × 720 with the test camera (the head model's origin
  from 9 to 16 cm from the camera in steps of 0.5 cm, frontal, and
  turned 10 and 20 degrees either way at 10 cm; at 10 cm the eyes are
  about 6.5 cm from the camera and about 570 px apart: a face that
  fills far more than the frame):
  at 10 cm up to 81 pixels are partly covered, of them 35 not covered
  at all, as two slivers where the mask's side edge meets its upper
  panel; at 10.5 cm four pixels are partly covered and none is bare; at
  the sweep's other poses none (pitch and roll at close range, other
  resolutions and a real face at that distance were not measured); and
  at one pose of a lowered, folded head one pixel is partly covered
  (the fold of ADR-0025's limit 1 at this seat: seven pixels at the
  fold pose before, accepted on 2026-12-13). On small faces (about 23
  to 36 px between the eyes) the lower lip's lower points can lie below
  the mask's edge.
  (ADR-0025's amendment of 2026-12-18; the maintainer, that day: "10cm
  틈은 받아들일게", "응 받아들임"; of the mask's fit on small and
  long faces "마스크 사이징 이슈는 일단 이번 버전에서는 통과"; and,
  asked whether the lower lip's lower end lying outside the mask's
  edge on small faces is accepted as a limit of this shape: "응"; entered
  by the coordinator; wording to be reviewed by them.) One limit
  of this style was accepted by the maintainer on 2026-12-07 ("멈춰도
  괜찮아 얼마나 있다고"; ADR-0025): a mask kept on a turned face can
  leave the nose uncovered. Such a frame is drawn so; it may stand for up
  to 11 seconds when that face is the only masked one and 1 second
  beside others, and under the face-lost setting "the last covered frame
  held still" it can be the frame that is held, for up to 60 seconds. It
  was found on two people with small camera faces, one of them enlarged
  1.5 times by the capture, at read turns of 39 to 44 degrees and once
  at 28.9; the 25 frames looked at are a lower bound; the turn bound
  does not bound it, and only one such frame under 38 degrees was looked
  at; that no mask starts on such a frame was measured on those
  recordings, not shown in general; ten other recordings with larger
  faces do not show it absent. It is not on purpose: a bare face is sent
  on purpose only under "show as is", under 비활성 (below), for a
  face that does not count (under `Covered` and `Holding`), and under
  the health-mask style for a face whose mask is not drawn after the
  hold's first mask (maintainer, 2026-12-21; wording to be reviewed).
  Under the 이모지 style (ADR-0015's amendments of 2026-12-11 and
  2026-12-15, each approved that day) a found face that counts is
  covered by its emoji, or by the picture the user chose in its place, with nothing
  under it, and a part of the face the emoji or picture does not reach,
  lags behind or leaves transparent stays visible; a face whose emoji
  or picture cannot be drawn, or whose picture is not held, is blurred
  over its region. The user's own picture is not measured as the six
  bundled ones were: one whose fully opaque centre is smaller than the
  least of theirs makes the status line say so while it covers. A frame
  so drawn is a covered frame, not the raw frame.
- `NotCovering`: the user has chosen 비활성 (ADR-0004's amendment of
  2026-12-13, approved that day; on Windows only while Garim's window
  is shown, see the Windows paragraph under `FaceNotFound`). No face is covered; the camera picture
  is sent with the background effect, if one is chosen. The status line
  says so for as long as it holds. It lasts until Garim quits: a restart
  of the loop keeps it, and Garim never starts in it. Detection, tracking
  and the policy's records go on meanwhile, so that the first frame
  planned after covering is switched on again covers every face that
  counts (which faces count goes on being decided meanwhile). Every cause of
  `Neutral` below still gives the neutral frame. The one control that
  sets it is the fourth choice under 가리는 방식 in the window; a test
  reads the sources for any other.
- `Holding`: detector miss, landmark `presence` below threshold or tracker
  lost-track buffer running. Keep the cover at the predicted pose and grow
  it by a safety margin for the grace period.
  Only a face that counts is held: a missed face that does not count has
  no region and does not make the frame `Holding` (ADR-0004's second
  amendment of 2026-12-20; maintainer, that day; wording to be reviewed
  by the maintainer).
  Under the health-mask style the enlarged region of a briefly lost
  face that counts is blurred, not filled, or the picture stands;
  after the hold's first mask it is left as the frame is, or the
  picture stands (maintainer, 2026-12-21; wording to be reviewed).
  Under the 이모지 style the enlarged region of a held or remembered
  face carries the emoji or the user's picture, which follows its
  enlargement, with nothing under it, or is blurred when no picture is
  held.
- `FaceNotFound`: no face that counts is detected or held after the grace period and
  the person signal does not say nobody is there (`Unknown` today). The
  output follows the user's setting: strong blur of the whole frame
  (default); a whole-frame cover (a solid black frame, with no pixel of
  the camera picture; maintainer, 2026-12-14: "검은색으로", "순수검정";
  ADR-0004's amendment of that day; until then also a picture);
  the last covered frame held still; or show as is.
  "The last covered frame held still" sends again a frame Garim's cover
  already drew covered: only a frame in which every cover region came
  from a detection in that same frame (none held or remembered), never
  one sent under "show as is" or under 비활성, never one older than 60 seconds; with no such frame the solid cover is sent and the
  status says that. A face, or part of a face, that the frame did not
  cover stays visible while it is held, which is the stated limit of
  this setting.
  This includes a face that was detected earlier and, lost past the
  grace period without its track being confirmed, was not remembered
  (ADR-0004, amendment of 2026-12-05).
  A frame drawn while a face that does not count is alive (detected in
  that frame, or missed and within its grace period) is never the frame
  held still (ADR-0004's amendments of 2026-12-20), nor is one drawn
  within one grace period of capture time (inclusive) after a frame in
  which a detection under 0.45 continued no face with a record
  (ADR-0004's amendment of 2026-12-27; maintainer, 2026-12-27; wording
  to be reviewed).
  The standing picture (the health-mask style only; ADR-0004's
  amendment of 2026-12-05): while a face that was shown masked a moment
  ago has a mask that cannot be trusted, the output may stand on an
  earlier frame instead of blurring that face, or, after the hold's
  first mask, instead of showing it: a frame that was drawn
  with every face that counted masked or blurred, or, after the hold's
  first mask, masked or, where the face was not trusted, beyond the
  two mask slots, held or remembered, left as the frame (a
  face that did not count may be bare in it; it may never have been
  sent; never a frame planned without covering, and never a live
  frame in which the cover could not draw a planned mask), of
  the same capture generation, for at most 11 seconds when that face is
  the only masked one (60 until 2026-12-06; changed on the maintainer's
  word of that day: "응 고쳐도 됨") and at most 1 second when there are
  others; after
  the bound the picture is live again with that face blurred, or,
  after the hold's first mask, with that face as the frame shows it
  (maintainer, 2026-12-21; wording to be reviewed). Both
  bounds are counted in capture time: the kept frame is at most that
  much older, by its capture, than the frame whose plan stands on it;
  the time the pipeline takes to send that frame is not part of the
  bound (the maintainer, 2026-12-09: asked "찍힌 시각 / 내보낸 시각",
  they chose the first; measured that day: stands of at most 10.956 s,
  the kept frame at most 11.028 s old at its send). A face that
  counted in the frame that stands is never bare in it, except, after
  the hold's first mask, one that was not trusted, beyond the two mask
  slots, held or remembered in that frame and was left as the frame
  was (a frame in which a trusted mask could not be drawn is never
  kept); a
  face that did not count then may be, also after it has come to count
  (maintainer, 2026-12-21; wording to be reviewed). This style
  never blurs the
  whole frame for a face that is found; found means a face that counts:
  a face that does not count, alone in the picture, gets the face-lost
  setting, the whole-frame blur included. The frame that may stand is kept
  under every face-lost setting while this style is chosen, in memory
  only, never logged or written.
  A bare face is sent on purpose in two cases only by the user's own
  choice, each said in the status line while it happens: "show as is"
  while a face is not found, and 비활성; and in two cases by rule: a
  detected face that does not count gets no cover of its own; beside a
  covered face it is sent bare, for as long as it does not count, and
  no status line says so; alone, the frame is the face-lost setting's
  and the status says that (`Covered`; ADR-0004's second amendment of
  2026-12-20; maintainer, that day; wording to be reviewed by the
  maintainer).
  The second case by rule: under the health-mask style, from the
  frame after the mask hold's first mask until the hold is dropped (by
  any Neutral cause, covering switched off, a change of style or the
  hold switched off, a capture silence, a reset or a new capture
  generation), a face that counts whose mask is not drawn (not
  trusted, beyond the two mask slots, or a trusted mask the cover
  cannot draw: no pose, or a mask that covers no pixel fully), and the
  region of a held or remembered face, are left as the frame is. The
  standing picture may stand, within its bounds, on a frame in which a
  face that was not trusted, beyond the slots, held or remembered was
  left so; a frame in which a trusted mask could not be drawn is never
  kept, and no stand reaches back past it, so such a face shows at
  once, live. The hold and its first mask survive frames decided
  `FaceNotFound` and `NoPerson`, and a face lost past its grace period
  (0.5 seconds) loses its mask: so a face that returns after no face
  that counts was detected for longer than that, so none is held, (the user
  looked down or away, or stepped out; someone comes into a picture
  nobody was in) is left as the frame is, with no blur and no standing
  picture, until its mask passes the start check; while no face is
  found the output is the face-lost setting's (under `NoPerson` the
  scene passes through with the background effect). Only the strip under
  the picture in Garim's window says so, once such a face has shown for
  one second in all (showings less than ten seconds apart are summed),
  and for up to one second after it last showed, while the window shows
  the picture (until 2026-12-25 "after one second": a face shown in runs
  shorter than a second, a second or more apart, was then never said;
  the strip now says so earlier and never later; with #963; the
  maintainer, 2026-12-25, shown both sentences and asked whether the
  rule's sentence may be changed so: "응"; entered by the coordinator;
  wording to be reviewed by them); the row and the tray do not, and on
  Windows the rule for a window that is not shown does not replace it
  (ADR-0004's amendment of 2026-12-21; maintainer, 2026-12-21: "ㄷ",
  "라", and, asked "이 규칙과 위의 대가로 병합해도 됩니까?", "1. 응";
  for the face that returns, "ㄴ", and for the trusted mask that
  cannot be drawn, "응"; wording to be reviewed).
  On Windows, while Garim's window is not shown (hidden to the tray, or
  minimised: the keeper's "not shown" counts both today; a design will
  define it [defined 2026-12-21: the paragraph below]), a loop sends no bare face under "show as is" (bare faces
  sent by a setting; faces that do not count are not marked): it sends
  what the default setting would, until the window is shown again; the
  same while the tray's presence is lost. (Whether 비활성 is bound by the
  same rule on Windows is decided with its control there; nothing sets
  it before. [Decided 2026-12-21: it is; the paragraph below.]) There Garim cannot know that
  a surface which says so is visible (a new tray icon sits in the
  notification area's overflow by default on Windows 11) (the
  maintainer, 2026-12-09: "네 생각대로 해", to the coordinator's
  proposal; not built at this writing [built by #874, and the clause on the
  tray's presence by #952; the paragraph below]: a condition of merging the
  Windows tray's presence and reader demand on Windows; wording to be
  reviewed by them). (Entered by the coordinator on 2026-12-09 on the
  maintainer's word of 2026-12-09; wording to be reviewed by them.)
  On Windows a loop sends no bare face by a setting while Garim's
  window is not shown: "show as is" is replaced by the strong blur and
  covering off (비활성) by on for that time. The same while the tray's
  icon is not known to be in the notification area: Garim has no tray
  icon, the system refused to show it, or the newest check of it was
  refused; and from Garim's start until the window has first said the
  icon is there. (On Windows the tray reports its presence since
  #618: until then it was never known and the two settings were never
  in force there.) An icon in the notification area's overflow counts as
  there, seen or not; a window covered by other windows with such an icon is not
  gated (#952). The user's settings return with the first drawn pass
  that counts while the tray's icon is there; for a window that is
  shown, at the pass in which the icon is found there again (#874,
  #952). Whether the tray's icon is there is what the window tells the
  keeper, once per pass, from a check made at most every 250 ms. While
  the system's shell does not answer, that check blocks the interface
  thread: nothing is handed until it returns (by the shell's own
  timeout, about 7 seconds by an analysis of the call, not measured),
  and at most until the stall bound and the keeper's next turn, as for
  a window that stopped drawing (a limit the maintainer accepted on
  2026-12-24, asked in plain words: "응 받아들임"; entered by the
  coordinator; wording to be reviewed by them). "Not shown" is
  what the keeper decides (ADR-0012): the window is minimised, the
  session is locked, it draws no preview (a screen other than the main
  one or the picker, a set-up step, or while Garim is being launched),
  or no drawn pass came within the lease (within the stall bound, 60
  seconds, while the interface thread makes no pass). A window covered
  by other windows, on another virtual desktop or on a display that is
  off counts as shown. A running loop is given the replaced settings in
  the call that reports the window not shown or the session locked; a
  loop that is still being started, when its start returns; a lapse of
  the lease or of the stall bound is seen at the keeper's next turn,
  which can be up to about 20 seconds later while Garim is listing
  cameras. Pairs planned before are not sent after, except one that had
  passed the last check (one frame); a loop that is being stopped may
  complete one send. A lock that the lock watch cannot read, or a watch
  that could not be made or has ended, is not seen (ADR-0012's amendment
  on the lock). A loop that was being started when the window went away
  sends under the settings it was started with until the keeper has it.
  While pairs are skipped the reader keeps the last frame it was sent,
  which may be a bare one, until the next frame or the neutral frame at
  the output limit. On every system a pair planned "show as is" is not
  sent once the loop's face-lost setting is something else (ADR-0004's
  bracket of 2026-12-21). (maintainer, 2026-12-21: "한계승인, 둘 다
  추천대로", "오케이"; entered by the coordinator; wording to be reviewed
  by the maintainer)
- `NoPerson`: nobody in the picture; the scene passes through; with 배경
  흐림 or 이미지, composited as under "show as is" (not reached until a
  person detector exists).
- Background effect (ADR-0028): With 배경 흐림 or 이미지 the camera
  picture is composited, before any cover is drawn, under a person matte
  run on that frame or on the one before it, or on an earlier one less
  than 200 ms of capture time and at most six frames older, of the same
  capture generation (ADR-0028's amendment of 2026-12-20; maintainer,
  that day: "응 해보자"); each matte is made from the run on
  the one frame it was run on, and no other frame's run or matte weighs
  in it. (Entered by the coordinator on 2026-12-17 on the maintainer's
  word of 2026-12-17, "누적을 없앰"; wording to be reviewed by them.) The
  face covers are drawn over the
  composite and a face's blur samples it (the coordinator's decision, to be reviewed by
  the maintainer with ADR-0028). Under `FaceNotFound` with the strong
  blur the camera picture is strongly blurred first and then composited
  under the matte over the chosen background (maintainer, 2026-12-11:
  "전부 응"). With no such matte (after a start, a switch-on of the
  effect or a new capture generation, a frame whose only matte is older
  than that rule allows, or a fault of the background model) 흐림 blurs
  the whole
  frame, with the covers over it, and 이미지 sends the picture alone, with
  no camera pixel and no cover; the whole-frame covers, the freeze and
  the neutral frame are unchanged (maintainer, 2026-12-10: "배경분리를
  아직 못했을 때 / * 흐림: 전체를 흐리게 / * 이미지: 이미지만 보이게";
  2026-12-11: "전부 응"). A frame drawn without a matte is never kept for
  the freeze or the standing picture, and a stand asked after it does
  not stand on a frame kept before it (the coordinator's decision, to be
  reviewed by the maintainer with ADR-0028).
- `Neutral`: start-up, device switch, resolution change, wake from sleep
  or any `Err` on the hot path send a neutral frame until the next
  processed frame. An error never falls through to the raw frame.
  A check on ONE face that fails and leaves that face without its mask
  (ADR-0024: a face whose pose cannot be computed gets no mask and
  is blurred, or the picture stands, or after the hold's first mask is
  left as the frame is) is not an `Err` on the hot path in
  this sense (maintainer, 2026-12-21; wording to be reviewed); a failed model run is, and sends the neutral frame
  (maintainer, 2026-12-05). A fault of the background model alone (an
  error, no answer within one second of capture time, counted while
  frames keep arriving from the later of the step's start and the first
  frame after a switch-on, a gap in capture or a new capture generation,
  or a panic of its
  own thread) is not an `Err` on the hot path in this sense: the frame
  is drawn as having no matte and the status says why (maintainer,
  2026-12-11: "전부 응"; for the panic, the same day: "그림만";
  ADR-0028).
  A loop that is late (no processed frame in time, and no error) may
  send a frame that is at most one second old by its capture: either
  again the last frame it already sent, unchanged, or a late frame
  composed under the plan made for that same frame. A matte is not part
  of the plan: a late frame uses the newest matte within the bound
  counted from its own capture, or none. It sends nothing by
  this that the cover policy had not decided for that very frame. A
  frame that shows the kept frame of "the last covered frame held still",
  or the standing picture of the health-mask style,
  is neither sent again nor sent late beyond the output limit. After an
  error, a panic, a detector restart, a stop, or a start that opens a
  new feed or finds none, nothing is sent again: the next frame sent is
  a new one (a pair's, or the neutral frame), and, if no new pair is
  sent first, the neutral frame comes at the output limit after the
  last attempt to send (plus the time the system takes to wake the
  loop); after the bound it is the neutral frame. A device switch or a
  resolution change still gives the neutral frame from its first
  capture error or the first frame of the new capture; a frame is sent
  again for at most the capture timeout before that, plus the time the
  system takes to wake the loop (maintainer,
  2026-12-03; ADR-0004's amendment of that day). A late frame is sent
  on every system; sending the last frame again is built for macOS and
  Windows and not for Linux (issue #327), where a loop with no new
  frame goes neutral at the output limit as before.
  After covering is switched on again, no frame planned without covering
  is sent once the output has read the change: such frames still on
  their way are skipped, nothing is sent in their place, and the last
  frame sent (a bare one) stays until the next frame planned with
  covering on is sent, or the neutral frame at the output limit. A frame
  sent without covering is never sent again after the change. One frame
  can still go out bare when the change lands in the instant between the
  output's last look at the setting and its send (ADR-0004's amendment
  of 2026-12-13).
  A process that dies (an abort inside a capture backend, ADR-0008) is an
  allowed outcome only because the driver then shows its "Garim is not
  running" frame and core dumps and error reports are switched off at
  start-up (on macOS within the limits ADR-0018's amendment of
  2026-12-29 lists), so no frame reaches disk.
  One more stated exception, on Linux only, accepted by the maintainer on
  2026-12-02 and narrowed when Garim's writer began to queue mapped
  buffers (ADR-0022, "What the maintainer decided", item 7): the
  v4l2loopback module allocates its frame buffers uncleared. Garim fills
  every buffer before it starts its stream, so once Garim's take has
  cleared the module's `keep_format` control, a reader that streams is
  not handed memory Garim did not write (in the device tests on 0.15.0,
  0.15.3, v0.15.4 and the module's main; 0.15.1 and 0.15.2 are admitted
  and not measured). What remains: (a) if another program left
  `keep_format` set, a reader can stream what that program left (its
  frames, or memory the module did not clear) until Garim's take clears
  the control; (b) a program that requests, maps or dequeues the
  device's buffers itself without starting a stream, in the milliseconds
  of a take before Garim has filled them, can read memory the module did
  not clear, which on a machine that captures can be a raw camera frame,
  and keeps what it mapped; (c) when a reader that is already streaming
  owns fewer buffers than the device has, Garim writes only those, and a
  program that maps the device's memory itself can read the others,
  which hold what earlier writers wrote, or memory the module did not
  clear if nothing was written to them since they were allocated. In
  none of these does Garim send the memory. The part about memory the
  module did not clear ends when the module clears its buffers at
  allocation; what other programs wrote to the device is theirs and
  stays outside Garim's reach. The exception excuses nothing else: no
  path of Garim's own code may send the raw frame.
- While covering is on every face that counts is covered (`Covered`;
  under the health-mask style after the hold's first mask, a face
  whose mask is not drawn is not, above; maintainer, 2026-12-21;
  wording to be reviewed); there is no "only my face" mode, because telling faces apart would be
  recognition: which faces count never depends on whose they are. So a
  real face that does not count yet (a second
  person entering; the user's own face under a new track id outside its
  held or remembered region) is not covered
  until it counts, at least 0.3 seconds and three detections later; one
  detected only now and then may not count for as long as that lasts; a
  real face whose detections all score under 0.45 does not count for
  as long as that lasts, after a start too (where it was covered at
  once until 2026-12-27): alone, the frame is the face-lost setting's;
  beside a covered face, it is bare (maintainer, 2026-12-27; wording to
  be reviewed); a
  frame that shows such a face may be sent again by a late output loop
  for up to a second and, under 마스크, may be the standing picture for
  up to 11 seconds, also after that face has come to count (ADR-0004's
  second amendment of 2026-12-20; maintainer, that day; wording to be
  reviewed by the maintainer).
- Tests for every new vision/render feature include a "model returns
  nothing" case (expects the cover policy above) and a "model errors or
  reports a timeout" case (expects the neutral frame at once); the
  output loop's hold of an already sent frame while the model does not
  answer, and the neutral frame after the bound, are tested once in
  `garim-app`'s pipeline tests. For the background model the second
  case expects the no-matte output and its status (ADR-0028).
- What the cover is for (maintainer, 2026-12-03): Garim exists for how
  its user looks in front of others. A cover on something that is not a
  face, a cover that flickers, or a grey flash is a failure of that
  purpose as a bare face is, not a side cost: a detection rule, a hold
  or a fallback is chosen with both measured, and none is traded for
  the other unseen. This weighs choices; it loosens no rule above (an
  error still never shows the raw frame).
- Wording: Garim "covers" faces. Never claim anonymity or identity
  protection in UI, docs or release notes.

## No recognition, no templates
- Forbidden: identity embeddings, face matching, face search, age/gender/
  emotion inference, per-person profiles, "remember this face".
- Landmarks live only in per-frame buffers; they are not serialized. The
  one state kept across frames is the artwork filter's of ADR-0015: per
  track, the smoothed centre, size and eye-line vector, in a table of
  bounded size that is cleared on a new capture generation, freed when
  the track leaves, and never logged or written (maintainer,
  2026-12-01).
  A second one is the landmark stage's of ADR-0024: per face that is
  given landmarks, at most two, the crop's centre, size and rotation,
  the smoothing filter's state for the 478 points, and one on/off bit;
  bounded, reset when the face has no landmarks in a frame and on a new
  capture generation, freed with the track, never logged, written,
  compared with anything or matched across faces or time (maintainer,
  2026-12-05).
  A third one is the scene light's of ADR-0025's amendment of
  2026-12-19: per capture generation, one number: the left-to-right
  brightness slope of the skin of the faces given landmarks, scaled and
  averaged slowly, and its averaging state; from faces' pixels; carried
  to the drawing by the frame's plan as its mask poses are; cleared on
  a new capture generation and whenever the cover policy is made anew
  (a start, a capture error other than a timeout, the rebuild after a
  panic, and every other reset of the policy), and held otherwise;
  never logged or written by the product, never compared with anything
  or matched across faces or time (the development example that
  replays clips prints it; shown to the maintainer in plain words and
  approved on 2026-12-20: "응"; entered by the coordinator on
  2026-12-19; wording to be reviewed by them).
- The tracker keeps, for detections under 0.45 that continue no
  reported track, at most 32 tentative tracks (a box, a score, times, a
  run count, and the detector's five points of the last detection until
  the next frame), with no id; dropped on its error, on a new capture
  generation, after one second unseen, or as the one seen longest ago;
  never logged, written or compared with anything beyond the box
  matching every track has (ADR-0004's amendment of 2026-12-27;
  maintainer, 2026-12-27; wording to be reviewed).
- The freeze of ADR-0004's amendment keeps one covered output frame in
  memory for re-sending, dropped in another capture generation and
  never logged or written.
- The hold of the health-mask style (ADR-0004's amendment of
  2026-12-05) keeps, per tracked face, which mask slot it has, since
  when it was shown masked, when it was last tried and whether it was
  refused, and, per hold, one bit: whether its first mask has been
  planned (ADR-0004's amendment of 2026-12-21); bits and times, no
  geometry, cleared with every Neutral cause, covering switched off, a
  change of style or the hold switched off, a capture silence, a reset
  and a new capture generation. With them go a bit on the plan (made
  with the landmark model's answers after the hold's first mask) and a
  bit on the kept frame (a region was left undrawn in it), each living
  as long as its plan or kept frame; bits only, never logged or written
  (maintainer, 2026-12-21; wording to be reviewed).
- Which faces count keeps, per face record, one bit (whether it was
  made while the exemption was open) and, per run of the policy, one
  flag (whether the exemption is open) and one capture time (the
  latest frame in which a detection under 0.45 continued no face with
  a record; kept through a capture silence, covering switched off and
  a change of style; maintainer, 2026-12-27; wording to be reviewed);
  bits and a time only, no geometry; the
  bit goes with the record, and all are cleared with the run
  (ADR-0004's second amendment of 2026-12-20; maintainer, that day;
  wording to be reviewed by the maintainer); and, in the policy, the
  ids of at most 32 tracks that took confirmation by place (from a
  remembered or a held confirmed record); an id goes when the tracker
  stops reporting it, with the capture generation and when the policy
  is made anew; no geometry (the table predates this amendment; named
  here for the first time; wording to be reviewed by the maintainer).
- For each masked face a pose (a rotation, a translation and a scale)
  travels with that frame's plan to the output thread; it is used only
  to draw its own frame, cleared when the plan is reused or a capture
  generation ends, overwritten when the plan is next built, and never
  read for another frame, logged, written or compared (ADR-0025).
- The background effect (ADR-0028) keeps the matte thread's
  probabilities and working matte (an outline, not a camera
  picture), the matte store's four mattes, the output thread's one copy
  and the mailbox's three input buffers (camera pictures downscaled to
  256x144): bounded, zeroed when the effect is switched off (the output's
  copy at that thread's next attempt to send, as on a new generation),
  freed with the loop (a matte thread left behind keeps its own until
  its step returns or the process ends; an inference thread left behind inside a step that does not return (a detection, a landmark run or the building of a model's session) keeps what it was working with until that step returns or the process ends: the frame it was given, its input buffers, its records of the faces it was tracking (the tracker's and the policy's, and the landmark stage's per-face state), and the stopped loop's settings and status; its camera mailbox can hold one newer frame, replaced by the newest while the camera still runs; none of it is sent, logged or written (maintainer, 2026-12-31: "전부 권고대로"; issue #1116)), never logged, written or compared. On the first frame of a new
  capture generation the store, the waiting input and the inference
  thread's input are zeroed at once; the output's copy at that thread's
  next attempt to send; the matte thread's input,
  probabilities and working matte when that thread next waits, after a
  step in flight returns. Under 그대로, once the matte thread has taken
  the switch-off (at once when it is idle; when its step returns when
  one is in flight), no background model is loaded and none of these
  buffers holds a camera picture. A step that never returns keeps the
  model and its one input for the rest of the loop, and a matte thread
  left behind when a loop stops keeps them until its step returns or the
  process ends.

## No network, no persistence
- Only `garim-app`'s updater module may use IP networking (TCP, UDP, DNS,
  HTTP clients), for one thing: the update check. A press of the button
  checks once, on every system (ADR-0026). On macOS Garim also checks by
  itself, about once a day, while the setting 자동 업데이트 is on (it is on
  by default and shown in Settings) and the running Garim's check of its
  own signature at start has passed; on Windows it does the same in a
  release build that runs from its installed place (ADR-0029's
  amendment of 2026-12-21; maintainer that day, asked whether automatic
  update is on or off by default on Windows: "켜짐"; entered by the
  coordinator; wording to be reviewed by them); on Linux, and in any
  other Windows copy, it never
  checks without a press (a value of the setting that cannot be read counts as off; a missing
  one as on) (ADR-0029; maintainer, 2026-12-11: "자동업데이트
  기본 활성화"; this sentence shown to them and accepted on 2026-12-13:
  "오케이"). A check is one request for the signed release file; it
  carries nothing about the user or the machine, and nothing is stored
  about when it was made, so under those conditions every start of
  Garim asks once, 30 seconds in. A start that a camera reader
  caused (macOS; ADR-0012's amendment of 2026-12-27) asks nothing and
  fetches nothing while its window has never been opened by the user;
  about 30 seconds after the user first opens the window it asks once,
  as any start does 30 seconds in (entered by the coordinator on 2026-12-28 on the maintainer's word of 2026-12-27, "최대한 다 구현하고 공개"; wording to be reviewed by them). One more kind of request, on macOS
  and on Windows (there the file is the Setup of the build's own
  target; #882), and only on the user's press of 지금 설치: the updater
  fetches the update file that a signature-verified release file named,
  from
  `https://github.com/ndotcom/garim/releases/download/v<version>/<file>`
  and its redirects under the check's host rule, with `User-Agent:
  Garim` and no identifier; like the check it tells GitHub that this
  address runs a version below the newest. One attempt per press, never
  repeated by itself; it ends after 20 minutes in all, and a read that
  stalls ends after 60 seconds (that bound does not cover the name
  lookup and the connection, which only the 20 minutes bound). With
  automatic update off, nothing is fetched or installed without a
  press (ADR-0029, section 11, and its second amendment of 2026-12-17;
  entered by the coordinator on 2026-12-17 for slice G9b2; wording to
  be reviewed by them).
  With automatic update on, on Windows (the default; a release build
  in its installed place only; ADR-0029's amendment of 2026-12-21,
  "Piece B"; the maintainer's words of that day are quoted there: the
  update inside the application, on by default, with as few presses as
  Windows allows; entered by the coordinator on 2026-12-21; wording to
  be reviewed by them): a check that found a newer version makes one
  download owed, by macOS's rule below, of the Setup file the verified
  release file names for this build's target; it is not made for the
  version that is the stored one, nor when the stored value cannot be
  read, and one that still waits is dropped when the setting goes off.
  Garim starts that Setup by itself only after it has said so: one
  notice row on the main screen for 8 seconds in which it was actually
  drawn, begun only when the window comes to be shown with the input
  focus, the session not locked, and a count of Garim Camera's readers
  that is known, fresh and zero; every condition is asked again at
  every drawn pass, and when one fails nothing is started. Windows' own
  prompt for the install follows; Garim does not answer it. One version
  is stored in the settings file before the start, and Setup is not
  started by itself again for that version; a press still installs it.
  Starting Setup opens no connection.
  With automatic update on (macOS only; the default; ADR-0029's
  amendment of 2026-12-19; shown to the maintainer in plain words and
  approved on 2026-12-19: "응"; entered by the coordinator that day
  for slice G9e; wording to be reviewed by them): a check that ended
  with a newer version makes ONE download owed; a failed check, one
  that ended while the setting was off, or one that ended while a
  download of that version was already running, owes none; an owed
  download not yet started is dropped when the setting goes off. Garim
  starts that download by itself only when the Version screen would
  offer it (where it could install; the start's sweep clean; the
  extension known on; the file not refused; no stop made in this run;
  the install neither spent nor already tried for that version), while
  no download runs, no file rests ready and no install is pending or
  running. It is the same request as a pressed download (the same
  address, bounds and no identifier), made at most once per such check
  and never repeated by itself: after a failure the next attempt is
  the next check that finds the version, or the user's press. While a
  file rests ready nothing is fetched, not even a newer version: the
  ready one is the one installed.
  An unattended install begins only after five unbroken minutes in
  which the count of Garim Camera's readers is known and zero, the
  window is not shown (hidden to the tray counts; minimised does not)
  and every other condition of an unattended install holds, with a
  ready file the run may still install; and then only after one read
  of the camera extension's state, asked at that moment, is served and
  answers that it is on. A read that fails, is not served within its
  bound, or is overtaken by a wake, the window being asked to show, a
  press, a quit, the setting going off or any condition ceasing to
  hold begins nothing, and five new minutes are counted. It is done as
  a pressed install is and is ended by the same things where they
  apply (it has no screen to leave: the window being asked to show
  ends it), and by the setting going off; it fetches nothing and opens
  no connection; the new Garim is started behind and, where its
  menu-bar item is there, without a window. A press always comes
  before it. After an install that failed, nothing more is fetched or
  installed in that run, except that after a wrong file, or a refused
  bundle whose unpacked copy was cleared away, only that version is
  barred. Garim's own restart (the camera set-up's) is held while an
  install is in hand. Nothing is told of an unattended update: no
  notice before, during or after, no change of the tray, no log line
  beyond fixed words; except the last window, shown when a failed
  install left no Garim in its place. Stated limits: a download
  already started by itself when the setting is switched off finishes
  and rests ready, and nothing installs it without a press; a window
  on another Space, and Garim hidden as a whole application, count as
  shown (nothing installs); a locked screen does not hold it
  back; a metered network is not detected; a Garim left running after
  a failed install stays on its version until it is started again;
  where the driver never serves a read, one read is asked every five
  idle minutes; while the restart is held for an install's worker that
  never answers, a Garim that is not shown shows nothing and Garim
  Camera starts no loop until Garim is quit from the tray.
  The pressed install (macOS only; ADR-0029's amendments of 2026-12-12
  and 2026-12-17 and of 2026-12-18; entered by the coordinator on
  2026-12-18 for slice G9d; wording to be reviewed by the maintainer):
  it begins only on the user's press of 지금 설치 on a ready file, or
  at the end of a pressed download while the window is visible and
  focused on the Version screen and no wake came since the press; and
  only on a read of the camera extension's state that was asked after
  the press and answered. Garim does it itself, with no helper and no
  password prompt: it writes any pending settings once and then writes
  no setting more, blocks reader starts and runs no loop; under the
  update directory it unpacks the verified file into `new/Garim.app`
  with `/usr/bin/ditto`, removes and proves absent the quarantine mark
  with `/usr/bin/xattr` and reads four keys with `/usr/bin/plutil`
  (each run with no environment variable at all), and checks the
  unpacked bundle's signature inside its own process, without going
  online; it renames `/Applications/Garim.app` to `old/Garim.app` and
  `new/Garim.app` to `/Applications/Garim.app`; when the second rename
  fails, the old one is renamed back; when the new bundle in place
  fails its check, it is moved to `refused/` and the old one renamed
  back; it removes the update file (also when the file or the unpacked
  bundle is refused, and after a put-back), and `new/` when an install
  stops early; then it releases its
  one-instance lock, starts `/Applications/Garim.app` through Launch
  Services and exits. It fetches nothing beyond the earlier download,
  opens no connection, and logs fixed words only: never a tool's
  output, a path under the home folder or the team identifier. Until
  the swap begins it is ended by a counted reader of Garim Camera, by
  the user leaving the Version screen or opening the window, by a wake
  and by a quit; from the moment the swap begins nothing ends it (a
  quit then is kept, and Garim exits after the swap without starting
  the new version); a swap that fails is undone as said; once the new
  version is started nothing is rolled back. One state has no time
  limit: when the swap failed and the old version could not be put
  back, no usable Garim is at the installed path, or Garim cannot tell
  what is there; Garim then shows a last window
  saying so and exits when the user closes it; until then reader
  starts stay blocked and the tray is gone, and an app that opens
  Garim Camera gets the extension's own "Garim is not running" frame,
  never a camera frame (no loop exists). (The earlier sentence
  that such an updater must first stop trusting the CI-held key was
  removed on the maintainer's word of 2026-12-11: ADR-0029, item 5.)
  Outside the
  app, one more: the Windows setup program may make one request, to
  Microsoft's documented address for the C++ runtime of its architecture,
  only when its runtime check failed and only after the user pressed the
  button for it (never in a silent run, which refuses); it sends nothing
  but the request, runs the file only when Microsoft's signature on it
  verifies, and falls back to the sentence and the address when the
  request fails (ADR-0010's amendment; maintainer, 2026-12-08: "응").
  What that request causes besides: Setup follows Microsoft's redirect;
  Windows' proxy settings apply, which may include looking up a proxy
  script on the local network; certificate checks may contact the
  certificate issuers' servers; Microsoft's installer and Windows' own
  protections act as for any download (maintainer, 2026-12-08: "응
  승인", to that sentence).
  Local IPC is allowed
  only in the forms ADR-0010 names, each with what it may carry; a display
  or bus that is not a local Unix socket is not used. `clippy.toml` disallows the std net
  types elsewhere, and the HTTP client's entry points from the change that
  adds the client; do not widen that list.
- Camera frames leave the host's process in one case only: they come
  to it from the capture process it started itself (ADR-0032; ADR-0010's
  amendments of 2026-12-29), through shared memory without a name that
  only that process is given (on Windows it takes it from its host at
  its start and nothing of the host is inheritable; on macOS it is sent
  after the code signature was validated); never
  to a file, never to another process. That process opens no camera when
  its dumps and error reports cannot be switched off, and on macOS none
  before it has validated its host's code signature. A fault of it (it
  cannot be started, it dies, a frame's header does not fit) gives the
  neutral frame. (maintainer, 2026-12-29: "승인함"; entered by the
  coordinator; wording to be reviewed by them; built on Windows by
  #1112 and on macOS by #1130: on both the product opens its camera in
  that process; not on Linux.)
- ONNX Runtime's own telemetry is off: the one function that may
  initialise it (the CI control `scripts/ort_create_env.py` aside,
  ADR-0007) loads the library only when `ORT_DISABLE_TELEMETRY` and
  `ORT_RUNNING_UNIT_TESTS` are both `1`, and builds its one environment with
  the API switch off too. CI proves on every platform that nothing is
  emitted or written (ADR-0007).
- Never write frames, crops, masks or landmarks to disk, logs, crash dumps or
  test snapshots of real users. Test fixtures are synthetic or CC0/consented
  images listed in `tests/fixtures/SOURCES.md`.
  One exception, for development only (maintainer, 2026-12-07: "허용"):
  a development tool under `examples/`, never packaged, may write the
  frames it observed sent as files, only when its user names a directory
  for them on the command line (off unless given; the directory must be
  empty and outside any git work tree; files are created, never
  overwritten). Such files can hold the camera picture unchanged (a bare
  face under "show as is"); they are scratch (`engineering.md`,
  "Development with a real camera") and never enter the repository. The
  product itself writes no frame, as before.
  A second development tool may write a picture, on another ground
  (entered by the coordinator on 2026-12-28 for #1045, on the
  maintainer's word of that day to rebuild the README with screenshots;
  wording to be reviewed by them): the example `fake_video`, never
  packaged, opens no camera (its video is generated, or a still picture
  its user names on the command line), and with `--shot <path>` it
  writes ONE picture of its own window as a PNG: only when its user
  names the path, outside any git work tree, created and never
  overwritten, refused before a window opens. What it writes is the
  window as drawn, with the preview it shows; it is how the documents'
  pictures are made (`licensing.md`, "Pictures in documents"). The
  window's code hands the pixels to a callback that only that example
  sets; `main.rs` sets none and a source-text test holds that. The
  product writes no picture of its window or of a frame, as before.
- `tracing` only: no `println!`/`dbg!` in library crates; never log pixels.

## Review checklist (used by the privacy-reviewer subagent)
1. Can any path send the raw frame outside the three allowed cases (`NoPerson`;
   `FaceNotFound` with the setting "show as is", on Windows only while
   Garim's window is shown; `NotCovering`, planned for a frame whose
   settings said 비활성)? After covering is switched on again, can a frame
   planned without covering still be sent, or sent again? Can the held frame of
   "the last covered frame held still", or the standing picture of the
   health-mask style, ever be a frame that was not drawn
   covered (aside from the limit ADR-0025 records for a mask kept on a
   turned face and, for the standing picture only, a face that did not
   count, and a face left without its mask after the hold's first
   mask), or be older than its bound? Name the state transition.
   Outside the allowed cases above, the standing picture's and the
   late loop's sending of an earlier frame, and a face whose mask is
   not drawn under the health-mask style after the hold's first mask,
   can a face that counts be sent bare? Is any frame with such a face
   kept for the freeze (it must not), and is the blur back after every
   cause that drops the hold? (maintainer, 2026-12-21; wording to be
   reviewed) Can a frame drawn while a face that
   did not count was alive (detected, or missed within its grace), or
   one within one grace period after a frame with a detection under
   0.45 that continued no face with a record, be
   kept for the freeze (it must not)?
2. Does any new dependency open an IP socket, use local IPC outside the
   forms ADR-0010 names, or open files outside the config dir? (The
   updater's TLS verifier reading the system's certificate store (on
   Linux, `rustls-native-certs`) is allowed (ADR-0026). The host
   reading the ONNX Runtime library and the model from its own
   installation, at the places ADR-0019 fixes, is allowed; so is opening
   camera and virtual-camera device nodes and reading the system's
   attributes about them, such as `/dev/video*`, `/sys/class/video4linux`
   and `/sys/module/v4l2loopback` on Linux, which is what capture and the
   virtual camera are; maintainer, 2026-12-02.)
   Also allowed (maintainer, 2026-12-15: "승인"; ADR-0030): reading the
   one file the user picks in the system's open panel, when they pick
   it (macOS and Windows), and writing and reading `own-cover.png` in
   the configuration directory, written through a sibling file
   `own-cover.png.<pid>.tmp` that exists only until it is renamed over
   it (removed on failure, and a left-over one of a killed process
   removed at the next write or start).
   One file outside the config dir is written by Garim itself, on Linux
   only: the autostart entry
   `<configuration home>/autostart/garim-camera-helper.desktop`, written
   when the user turns on the setting that lets an app's use of Garim
   Camera start Garim, and removed when they turn it off. The setting is
   off until the user turns it on; nothing writes the entry unasked
   (maintainer, 2026-12-02: "응"; wording to be reviewed by them). What
   writing it takes is part of this and nothing more: the `autostart`
   directory is created when it is missing and left in place, and the
   entry is written through a sibling file
   `garim-camera-helper.desktop.<pid>` that exists only until it is
   renamed over the entry (removed on failure, and a left-over one of a
   killed process removed at the next write), so that a desktop never
   reads half an entry (entered by the coordinator on 2026-12-02 on the
   maintainer's word to proceed; to be reviewed by them).
   Garim also deletes in one place outside the config dir, on macOS: its
   update directory, `<the user's cache directory>/<Garim's bundle
   identifier>/update` (maintainer, 2026-12-14: "응", to this sentence
   as it was shown to them; the clause on a listing that fails was added
   after, as a precision the privacy reviewer found, and removes nothing
   more). It does so at a start that has taken the one-instance lock and
   opens the window; a start that a camera reader caused has no window
   and does not sweep until the user first opens its window, and sweeps
   once then, before any act of the update (entered by the coordinator on 2026-12-28 on the maintainer's word of 2026-12-27, "최대한 다 구현하고 공개"; wording to be reviewed by them), and only when its program runs from
   `/Applications/Garim.app`. It deletes there: an entry named `new`,
   `old` or `refused` (in any ASCII letter case): a directory with
   everything under it, anything that is not a directory by itself (a
   link is removed, never followed); and anything that is not a
   directory whose name ends in `.zip` (in lower case) and consists only
   of ASCII letters, digits, `.`, `_` and `-` (at most 250 bytes), or
   such a name followed by `.part` (a directory of such a name is left).
   Everything else there is left and counted (a listing that fails
   partway ends the sweep: what was removed stays removed, and one
   warning is logged without counts). The update directory itself and
   the directories above it are never removed. When removing such a
   directory fails, Garim gives every directory of that tree that it can
   reach, its top included, mode 0700 and tries once more; the modes
   stay if that fails too. It also writes there, only for a pressed
   download (ADR-0029's second amendment of 2026-12-17; entered by the
   coordinator on 2026-12-17 for slice G9b2; wording to be reviewed by
   the maintainer): the update directory and its parent are made, mode
   0700, when missing; `<file>.part` while a download runs, renamed to
   `<file>` only when its length and SHA-256 are the signed ones. A
   download removes its own `<file>.part` after its own failed attempt,
   not after it was stopped; everything else is removed only by a
   start's sweep, as above. After a failure of the directory's own
   check an empty `<file>.part` (mode 0600) and empty directories (mode
   0700) can remain where a link at the update directory or its parent
   pointed, which can be outside the update directory; only the same
   user can plant such a link. Nothing else is written through it: the
   file is created empty and the check refuses before a byte of the
   update is written, and nothing is removed by a path that may have
   been swapped. A
   download is stopped before a restart releases the one-instance lock,
   and at quit; once stopped it creates, renames and removes nothing
   more, though its thread and connection can live until its next read
   returns (at most 60 seconds in a stalled body, at most the rest of
   the 20 minutes while it resolves or connects) or the process ends.
   Never a frame, an image, a landmark or a log is written there. Garim
   also asks, once per run when its check at start has passed, whether
   the user may write `/Applications` and the installed bundle: two
   questions that open and change nothing and raise no prompt. It
   writes nothing else there. Nothing is swept unless the update directory,
   its parent and that parent's parent are real directories of one owner
   whose mode bits give neither group nor others write, the update
   directory's mode has no group or other bit at all, and its path holds
   no `..`; access control lists are not read. A log line gives counts
   only, never a name or a path.
   On Windows Garim writes a log to `logs` inside its configuration
   directory (`%LOCALAPPDATA%\garim\logs`): at most three files of
   1 MB, written only by the running Garim that holds the one-instance
   lock; it holds the fixed words and numbers Garim logs, and at the top
   of each file one header line (Garim's version, the processor
   architecture and the count of failed start-up protection steps), and
   nothing else: never a pixel, a landmark, a path under the user's
   folder or a name; only records of Garim's own crates reach the file (other
   libraries' records go to standard error alone); it stays after
   uninstalling and is removed by deleting that folder while Garim is
   not running: while it runs, a record written more than a minute
   after the last attempt opens `garim.log` by name again, which makes
   the `logs` directory (and the configuration directory above it)
   again when it is missing, holding only the log. (ADR-0032;
   maintainer, 2026-12-29: "승인함"; entered by the coordinator;
   wording to be reviewed by them; built by #1083, #1091 and #1092; the
   header line and the reopening entered on 2026-12-30 as precisions of
   what was built, to be reviewed with the rest.)
   One more place holds files that Garim causes to be written outside
   the config dir, on macOS, while the background effect's multiclass
   model is used: Garim's own cache directory, `<the user's cache
   directory>/<Garim's bundle identifier>/coreml/` (maintainer,
   2026-12-14: "응 승인", to the sentence then shown; the final wording
   shown to them before the change that carries it merged: see ADR-0007's
   amendment of 2026-12-14). Garim creates that directory and its parent
   when they are missing, private to the user, and in it ONE entry whose
   name is formed from the bundled model's hash, the settings and the
   versions of the runtime, of the `ort` crate and of Garim. Into that
   entry ONNX Runtime's CoreML provider writes the bundled model's
   converted and compiled form (its graph and weights, about 32 MB): no
   frame, crop, matte or landmark, and nothing of the user's. The entry is
   kept and reused across runs. Before a build Garim removes everything
   else directly under `coreml/` (an entry of another version, and any
   file or link a user put there; a link is removed, never followed), and
   it removes the one entry after each build that failed (at most two in
   one call: it tries once more, and the second failure is final). It lists and removes nothing unless `coreml/` and its
   parent are real directories, and it never names or removes anything
   outside `coreml/`. Apple's runtime keeps a cache of its own for the
   same compiled model, which Garim neither names nor removes (its place
   and size in an installed Garim are measured on the test build and
   recorded in the amendment). None of this is removed when Garim is
   removed by dragging the app to the bin. A log line gives kinds, counts
   and times only, never a name or a path.
3. Is any biometric-looking data computed, stored or sent?
4. Do new error paths go to `Neutral` or `Holding`, never to pass-through,
   with covering on and with it off?
   (A fault of the background model alone is a stated exception, as the
   per-face check of ADR-0024 is: it
   gives the no-matte output of ADR-0028, which is never the raw frame.)
5. Is ONNX Runtime still initialised in one place, behind the two
   environment switches and with `with_telemetry(false)`, and do the CI
   telemetry checks still run with their control?
