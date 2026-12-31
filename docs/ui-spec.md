# Garim UI specification

Status: draft v5. History: v2 followed two red-team reviews, v3 applied
ADR-0004, v4 collapsed the UI to one window after the onboarding review
(`docs/ui-review/redteam-onboarding.md`), v5 rebuilds the visuals on SEED
Design, makes the window a narrow portrait and rewrites the copy. The
visual system is in `docs/design/README.md` (tokens in
`design/tokens.json`). Items that change `garim-core`/`garim-vcam`
behaviour are in section 10 and need ADRs.

## 1. Principles

- Garim is an appearance tool: people use it so they do not have to show
  their bare face. It is not an anonymity or security tool (ADR-0004).
- Daily use needs zero interaction: Garim wakes when a meeting app reads
  "Garim Camera" and rests when it stops. It also runs the camera while
  its own window is shown, for the preview, and only then (maintainer,
  2026-12-02).
- One window, three controls. Anything a user does not need every week
  lives in Settings or Help, or is not shown at all.
- One sentence and one action at a time. Help for a failure appears only
  when that failure happens.
  A panel's body may be two sentences where the second says what to do
  next, as the strips for the last bare frame and for another feeder
  already are.
- UI copy says "cover" (가리다). It never claims anonymity.
- Copy is written the way people talk (Korean in 해요체), says what the
  user gets or must do next, and does not advertise product virtues such
  as on-device processing. Buttons and headlines carry no full stop.

## 2. Surfaces (complete list)

1. **Main window**: top bar, preview with the state badge, three controls.
2. **Tray icon and native menu**.
3. **Notice** (a strip in the window and the tray icon): a meeting app is using the normal camera.
4. **Settings**: one screen, with three info screens (the maker's story,
   the maker, the version) behind its last rows (7.1).
5. **Help**: a screen of the main window, opened from the main window or
   the tray menu; Garim opens no web address for it. In 0.1.0 it is ONE
   page of nine question rows (an accordion, by the maintainer's
   request of 2026-12-17: "도움말 화면에서 나열된 텍스트로 하지 말고
   아코디언으로 구현해줘"): each row is the question, bold, with a
   chevron at its trailing edge (down when closed, up when open), and
   the whole row is the control; pressing it shows or hides its answer
   under it. All rows start closed; several may be open at once and a
   row stays as the user left it for as long as Garim runs (through
   leaving Help and coming back, hiding the window and a change of
   language; it is kept in memory only, never written); nothing is
   animated (the maintainer, the same day: "추천대로"). Tab moves from
   the bar's buttons through the rows and back to the bar, Enter and
   Space open and close, and while a row has the focus the arrow keys,
   Page Up, Page Down, Home and End scroll the page (the rows are the
   Tab stops here; the page is no stop of its own). Under a dialog that
   stands over Help no key and no accessibility action opens or closes
   a row. No word of a question or an
   answer changed with this. Each row can still be addressed by its
   index, so that a button elsewhere may later open Help at a row; none
   does in 0.1.0. There is no list of pages and no keyboard shortcut
   for Help. A stated cost: the questions are no longer headings, so a
   screen reader's heading navigation finds only the screen's title;
   each row is a button that carries its open or closed state.
   (Entered by the coordinator on 2026-12-08 under the maintainer's
   delegation; wording to be reviewed by them.)
   One row (question and answer) is about the Mask style, after the
   row on a blurred picture; all four of its lines are drafts. Title: "얼굴이
   흐려지거나 마스크 없이 보이거나, 영상이 잠깐 멈춰요" / "A face is
   blurred or shows without a mask, or the picture stops for a moment".
   First paragraph: "마스크 방식에서는 카메라가 켜진 뒤 첫 마스크를 씌울
   수 있을 때까지 얼굴을 흐리게 가려요. 그 뒤로는 흐리게 가리지 않아요.
   마스크를 씌우지 못한 얼굴(방금 들어온 사람, 세 번째 사람, 많이 돌린
   얼굴)은 마스크 없이 보여요. 씌운 마스크를 믿을 수 없게 되면 먼저 몇
   초 동안 조금 전 영상을 그대로 보내기도 해요." / "With the Mask style,
   when the camera starts Garim blurs faces until it can place the first
   mask. After that it draws no blur: a face it can't mask (someone who
   has just come into the picture, a third person, a face turned too far)
   shows without one. If a mask can no longer be trusted, Garim may first
   send an earlier picture for a few seconds." Second paragraph: "마스크를 아예 쓸 수 없으면 얼굴은 계속
   흐리게 가려져요. 다른 방식을 골랐다가 '마스크'를 다시 고르면 다시
   시도해요. 가림 창을 닫아 둔 동안에는 영상 위의 안내가 보이지 않아요."
   / "If masks can't be used at all, faces stay blurred. Choose another
   style and then "Mask" again, and Garim tries again. While Garim's
   window is closed, nothing on screen tells you this." The only way
   back it names is choosing another style and then 마스크 again.
6. **The last window** (macOS, with the slice that installs): one
   window on a screen of its own, shown when an update left no usable
   Garim at its place or what is there is unknown; no Back and no bar
   buttons; the releases page as a link row; the process exits when it
   is closed. Two texts (draft strings, on the maintainer's wording
   list). Nothing usable at the path: title "가림을 다시 설치해 주세요"
   ("Please install Garim again"), body "업데이트를 마치지 못했어요.
   릴리스 페이지에서 가림을 받아 다시 설치해 주세요. 이 창을 닫으면
   가림이 종료돼요." ("The update could not be finished. Please
   download Garim from the releases page and install it again. Garim
   quits when this window is closed."). What is at the path is
   unknown: title "업데이트가 중단됐어요" ("The update was
   interrupted"), body "가림이 그대로 있을 수도 있고 없을 수도 있어요.
   가림이 시작되지 않으면 릴리스 페이지에서 받아 다시 설치해 주세요. 이
   창을 닫으면 가림이 종료돼요." ("Garim may or may not still be in
   place. If Garim does not start, please download it from the
   releases page and install it again. Garim quits when this window is
   closed.").

There is no wizard, no popover, no separate dialog window, no apps list
and no status dashboard. The one dialog there is, for a quit that would
cut an application's video (section 5), is drawn inside the main window.

## 3. States

Four tray glyphs, readable as monochrome silhouettes at 16 px. The mask
glyphs are a health mask seen from the front with its two ear loops,
after the application icon's mask, not a face (maintainer, 2026-12-08).
Precedence,
highest first: Normal camera in use > Setup needed > Face covered > Resting.

| Glyph | Label (ko / en) | When |
| --- | --- | --- |
| Camera | 일반 카메라 사용 중 / Normal camera in use | A meeting app reads a video device other than Garim Camera |
| Mask with dot | 설정 필요 / Setup needed | Camera permission or Garim Camera missing |
| Solid mask | 얼굴 가리는 중 / Face covered | An app reads Garim Camera |
| Hollow mask | 쉬는 중 / Resting | No process that this Garim started holds a camera, and no application reads Garim Camera. It claims what Garim knows and no more: Garim does not see the device or its light (ADR-0032; until 2026-12-29 this row was also said while the camera was on for the window's own preview, which was wrong) |
| Hollow mask | 미리보기 중 / Previewing | The camera is on and nothing is sent to an application (a live loop whose picture goes to no application; a known count of none) |
| Hollow mask | 카메라를 닫는 중 / Closing the camera | A camera's end is awaited and has not returned: a loop's camera is being ended, or a capture process that a start left behind (a start that failed, or one given up because it was no longer wanted) has not exited |
| Mask with dot | 카메라를 놓지 못함 / Camera not released | The camera's end has not returned within five seconds (for a capture process a start left behind: of that start's return): something needs the user (quitting Garim releases it) |

While the setup guide's checking frame stands, shown or not, the tray
reads 준비 중; on a setup step it reads 설정 필요. A launch with camera
access not asked begins on the checking frame (the guide waits for Garim
Camera's state first), so the tray reads 준비 중 for that moment. The
guide's "finding" screen (4.1) reads 준비 중 too, since it asks nothing
of the user; its "state unreadable" screen reads 설정 필요 like the other
setup steps. (Entered by the coordinator on 2026-12-09 from the two
lanes' designs; wording to be reviewed by the maintainer.)

The running glyphs mean "frames are being sent for an application that
reads Garim Camera, or that read it until a few seconds ago": with the
window not shown the camera stops a moment after the last application
stopped reading (half a second on macOS, two seconds on Windows; up to
six when Garim cannot tell), and until then the glyph and the row say
what is being sent, not "resting" (ADR-0012's amendment of 2026-12-04).

While a bare face is being sent (the setting "show as is" with the face
lost and an application reading, or the last frame sent that way) (bare
faces sent by a setting; a face that does not count, bare beside a
covered face, is not marked: the window and the tray go on saying that
faces are covered, 7.0), the
tray shows the Camera glyph, never a mask: it already means "your face is
going out". The tooltip and the menu's first line carry the bare-face
warning first (maintainer, 2026-12-02).

The tray decides in this order; the first match wins.

| # | When | Glyph | Tooltip and the menu's first line |
| --- | --- | --- | --- |
| 1 | A bare face is sent, was the last thing sent, or is shown in the window ("show as is") | Camera | The bare-face warning first |
| 2 | A meeting app reads the normal camera | Camera | That row's sentence |
| 3 | Camera permission not decided yet or off, or Garim Camera missing | Mask with dot | That row's sentence |
| 3a | The camera's end has not returned within five seconds of being asked (for a capture process a start left behind: of that start's return) (a set-up row, 3, comes before it) | Mask with dot | "Garim couldn't release the camera. Quitting Garim releases it" / "가림이 카메라를 놓지 못했어요. 가림을 종료하면 풀려요" |
| 3b | A camera's end is awaited and has not returned: a loop's camera is being ended, or a capture process that a start left behind (a start that failed, or one given up because it was no longer wanted) has not exited | Hollow mask | 카메라를 닫는 중 / Closing the camera |
| 4 | No loop runs or is starting, nothing asks for one (window hidden, no reader known) and no camera's end is awaited (a capture process left behind by a start counts as an awaited end), whatever earlier start error other than camera permission was kept | Hollow mask | 쉬는 중 / Resting |
| 4a | A live loop's picture goes to no application (a known count of none, and none until a moment ago); where the reader count is unknown the tray keeps the solid mask and the row's badge as before | Hollow mask | 미리보기 중 / Previewing |
| 5 | A loop runs and gives no covered picture: stopped, another program feeds Garim Camera, inference unavailable, Garim Camera cannot be fed | Mask with dot | That row's sentence |
| 6 | Starting, preparing | Hollow mask | That row's sentence |
| 6a | One of the background effect's notes applies (section 4) on "Face covered", "Nobody in the picture" or "Face not found (blur setting)", while an application reads Garim Camera, or the count is not known | Mask with dot when the effect cannot run (a hung run included); the row's own glyph when the background is only getting ready | The note's sentence, the window's |
| 7 | Face covered, the three face-not-found covers (blur, solid, image), nobody in the picture, while an application reads Garim Camera, or the count is not known | Solid mask | That row's sentence |

(Rows 4a, 6 and 7 entered by the coordinator on 2026-12-08 under the
maintainer's delegation; wording to be reviewed by them.)
(Rows 3a, 3b and the new sentences of 4 and 4a entered by the coordinator
on 2026-12-29: ADR-0032, layer 2; the maintainer approved the words
"미리보기 중", "카메라를 닫는 중" and the not-released sentence that day;
the Korean follows the file's register. A start under way is never
"Resting": it shows the window row's own badge (row 6); during a stop's
join after the camera's end returned the tray rests. In the window, while
an end is awaited the row is the badge "카메라를 닫는 중 / Closing the
camera" with no strip and no picture, and "준비 중 / Getting ready" follows
only when a start really begins; when the end is overdue the row is the
badge "카메라를 놓지 못함 / Camera not released" with the sentence of row
3a as its strip, no button and no picture. The closing row is also shown
after a start that failed or was given up while a capture process it left
has not exited, with no strip, no button and no picture, also where the
start failed: the failed start's own row and its "Try
again" follow only when that process has exited, and no start is made
before. When that process does not exit, the row is "Camera not released"
with the sentence of row 3a and no button: "Try again" is not offered,
because no start can be made until Garim is quit. After a start that was
given up (for instance: the window was hidden or the screen locked while
it started, with no application reading Garim Camera; a quit gives a start
up too) nothing else is shown: no start
error is kept, and the next time the window is shown the start is made
again. On macOS a window that another window covers completely is not
shown in this sense (ADR-0012): the camera stops, or a start is given up,
and the start is made again when the window is uncovered; the covered
window keeps its last drawn row meanwhile. On Windows a covered window
counts as shown. With the capture process, "Closing the camera" is shown for at
least one of the keeper's turns after a start whose capture process had
not exited when the start returned (ADR-0032's amendment of 2026-12-31).
A limit where the camera is opened in Garim's own process (macOS and
Linux at this writing; on Windows it is in a capture process since
#1112): a camera that Garim itself still holds can still be reported as
"another app may be using it" at the next open.
Wording to be reviewed by the maintainer.)
(Row 6a entered by the coordinator on 2026-12-11: with the window hidden
the tray is the status line, so a frame that goes out without a matte is
said there too; no notification is added. With no reader the tray rests
as rows 4 and 4a say. Wording to be reviewed by the maintainer.)

Under "show as is", once such a frame was sent, a hidden Garim keeps row 1
until a later frame replaces it or Garim quits: on macOS and Linux that is
a new loop's frame; on Windows the running loop's own next frame, which is
blurred while the window is not shown (ADR-0012). Where the reader count is unknown
(Windows and Linux today), a shown window with a covered picture gives the
solid mask though no reader is known: the over-claim is "an app reads",
never "covered". A transient that lasts (a permission prompt, a repeating
neutral frame) stays hollow on purpose.

On macOS an application that starts reading Garim Camera starts the loop
of a running Garim whose window is not shown, while Garim's menu-bar icon
is present and camera access is granted; the tray then follows rows 5 to
7 (준비 중 with the hollow mask while it starts). Row 4 does not cover that
state, nor the one in which an application is known to read, no loop
runs and the last start failed: that shows the failed start's row and
its glyph for as long as the reader stays known. Opening the window while
a reader's loop runs shows that loop; nothing restarts. While the window
is shown, an application that starts reading (a count of zero, then
above zero) starts a failed start again at once, whatever its error; a
loop that ended by itself is not started again by it, only by the user.
While the window is not shown that also needs the icon present and ten
seconds since the last start made for a reader. A loop kept for a reader
that feeds Garim Camera nothing is released after ten seconds. The count
reads unknown until camera access is known to be granted and while a
running loop's session is not feeding, on macOS as on Windows and Linux.
(Entered on the maintainer's word to proceed; wording to be reviewed by
them.)

Precedents: Mullvad VPN maps its tray icon by what the user is exposed to
(row 1); Nextcloud and Syncthing Tray give failures their own icon, worst
first, and Nextcloud gives "please sign in" its own (rows 3, 5); Tailscale
and OBS keep a stopped state nobody waits on off the icon (row 4);
Syncthing Tray carries "connecting" in the text on its idle icon (row 6);
OBS, Tailscale and Nextcloud fold several good states onto one icon (row 7).
(Maintainer, 2026-12-02.)

In the main window the state is a badge at the top left of the preview, with
the app name when known ("얼굴 가리는 중 · Zoom"). The badge is solid so it
reads on any video: green for face covered, yellow for setup needed and
normal camera in use, dark grey for preparing and for looking for a face. A
longer explanation, when one is needed, goes in the strip along the bottom
of the preview ("얼굴을 못 찾아서 영상을 흐리게 했어요"). The strip is
a black band at a fixed opacity of 80 percent over the bottom of the
preview, with white text, the same in both themes, so that the picture
shows through it; its button is white with dark text and its close mark
white (maintainer, 2026-12-13: a translucent black band; shown at 80
percent: "응"; a lighter band would need a focus-ring colour of its own).
(The colours' list entered by the coordinator on 2026-12-08 under the
maintainer's delegation; wording to be reviewed by them.)

There is no Pause, no Off and no manual whole-picture cover. To stop video
the user uses the meeting app; to show a bare face they select the normal
camera in the meeting app (explained in Help).

## 4. Main window

The window is a narrow portrait: 420×588 logical px at first launch,
resizable in height only. From top to bottom:

- **Top bar** (52 px): the app name "가림" and two icon buttons, Settings
  and Help. It doubles as the title bar (4.3). Each button is added
  with its screen (Settings with track A4's settings task, Help with
  its help task), and the state rows' actions below with the help
  task, so no button that does nothing is ever built. 다시 시도 on the
  rows of a failed start arrives with the recovery work instead: what it
  does (start the camera again) exists already. It sits in the strip, at
  its trailing end.
  THE WINDOW'S ICONS are Lucide's (maintainer, 2026-12-14: "Lucide 로
  가자"; ADR-0005's amendment of that day): the gear, the help mark, the
  back arrow, the close cross (the bar's, on Windows and Linux, and the
  notice strip's), the navigation chevron and the mark after an address
  that opens elsewhere. Each is drawn from its unmodified file as
  strokes in an 18 pt box, stroke 1.5 pt, in the colour, hit area, name
  and focus ring its place had before. As built (against the earlier own
  drawings): gear about 15 pt across (16), help mark 15 (14), back arrow
  10.5 wide (14), close cross 9 (12), chevron 4.5 × 9 (6 × 12), link mark
  about 13.5 (12); none needs a larger box (the UI lane's look decision
  from the built pictures). Garim's own marks stay its own: the tick and
  its badge, the radio mark, the mask-shape outlines, the tray glyphs.
- **Preview** (16:9, full content width), with the state badge at its top
  left: always the real processed camera
  picture, never an illustration. When no app is connected it starts only
  if the user opened the window, and the camera light is on while it runs;
  it stops when the window is closed, hidden to the tray or minimised,
  and while Settings or one of its info screens replaces the main view (with a meeting app
  reading Garim Camera the camera stays on for it, as when hidden).
  The picture is shown as it is sent, not mirrored (maintainer,
  2026-12-02).
- **Three controls** directly under the preview, on the same surface with no
  divider between them:
  - 가리는 방식: 마스크 / 모자이크 / 이모지 / 비활성
  - 마스크 종류 and 마스크 색상: two shape buttons, a 1 px divider,
    then six round swatches, all of a swatch's 32 px and at the
    swatches' 16 px gaps. Two titles stand over the row in place of
    the one 마스크 색: 마스크 종류 at the row's left, over the shape
    buttons, and 마스크 색상 starting at the first swatch's x
    (maintainer, 2026-12-14: "타이틀을 '마스크 종류', '마스크 색상'
    으로 해당부분의 x좌표로 각각 놓으면"). The selected colour's name
    is not shown (maintainer, 2026-12-14: the name's text is removed;
    each swatch keeps its name for a screen reader)
  - 배경: 그대로 / 흐림 / 이미지
  The 배경 row came with the background effect (#676; maintainer,
  2026-12-02, on the layout leaving room for it).
- Settings opens in the same window (back arrow returns).
- Launching Garim while it runs opens this window.

The middle control depends on the cover mode. Its slot keeps one height,
so changing the mode never moves the other controls or resizes the window.

| 가리는 방식 | Middle control |
| --- | --- |
| 마스크 | 마스크 종류: two shape buttons; a divider; 마스크 색상: six swatches; no colour name shown |
| 모자이크 | 모자이크 크기: 잘게 / 보통 (default) / 크게 |
| 이모지 | 이모지: six bundled choices, and a seventh tile, 내 그림, for a picture the user chose (shown only while one is held or while 내 그림 is the stored choice; "내 그림으로 가리기", below); no name shown (maintainer, 2026-12-14: "설명텍스트 여기도 제거") |
| 비활성 | no control: one sentence, "얼굴을 가리지 않아요"; on Windows, while the loop is handed covering on in the choice's place (the window not shown, the session locked, or the tray's icon not confirmed), "지금은 적용되지 않아요" / "Not in effect right now" (#954) |

비활성 switches face covering off (ADR-0004's amendment of 2026-12-13;
maintainer, 2026-12-13: "가리기 안쓰는 선택지도 필요할 것 같아. 배경만
지우고 싶을 수 있어서", named 비활성). It is not a style: the three
covering styles are stored as before and the last one stays stored while
비활성 is chosen; 비활성 itself is never written to the settings file and
lasts until Garim quits (a restart of the loop keeps it; Garim never
starts in it). While it is chosen (on Windows only while Garim's window
is shown; `privacy-invariants.md`, 2026-12-21) no face is covered and the camera
picture goes out with the background effect, if one is chosen; the
window's badge and strip and the tray say so for as long as it lasts (the
rows in the table of states below), and Settings notes under 얼굴을 못
찾았을 때 that the setting is not used meanwhile ("가리는 방식이
비활성인 동안에는 쓰이지 않아요"), the only note under that group since
2026-12-14; nothing there is disabled. Help has a
sentence for it in each of its two places about a bare face. Pressing any
of the other three segments switches covering on again with that style.
(The strings are drafts; wording to be reviewed by the maintainer.)

**내 그림으로 가리기** (ADR-0030; ADR-0015's amendment of 2026-12-15; the
maintainer's answers of that day). Under 이모지 the user may cover with a
picture of their own.
- **The controls.** Beside the row's label, links, not tiles: 지우기 and
  바꾸기 while a picture is held, and also while 내 그림 is the stored
  choice and none is held (the missing state); 내 그림 고르기 alone when
  neither holds (바꾸기 is shown whenever 지우기 is). No chevron. Keyboard order: 지우기,
  then the add or change link, then the tiles. The links are outside the
  row's radio group, so that an arrow key never opens a panel (WCAG 3.2.1
  and 3.2.2; GNOME's Background panel keeps "Add Picture…" outside its
  grid). The add or change link is shown only on a system that has an open
  panel (macOS and Windows; ADR-0010); 지우기 is shown on every system
  under its condition. After 지우기 by keyboard the focus goes to the add
  link where there is one; a pointer 지우기 moves no focus.
- **The seventh tile**, 내 그림, is an ordinary choice of the group. It
  shows the picture as the cover uses it (cropped to a square around its
  centre); it is shown only while a picture is held, or, empty, while
  내 그림 is the stored choice and none is held (the empty tile carries
  the missing sentence as its accessible description). On a system without a
  panel it is shown under the same condition and can be removed, not
  changed.
- **고르기 / 바꾸기** asks the system's open panel for one PNG or JPEG;
  the window goes on drawing while the panel is up. A picture that is
  taken becomes the choice at once and is kept for the next start; a
  newer pick replaces an older one, and a cancel changes nothing.
- **지우기** acts at once, with no question: the picture and its stored
  copy go. The choice changes only when the own picture was the one in
  use (it becomes the first emoji); with a bundled emoji chosen, the
  choice stays.
- **What the strip says**, only under 이모지, on the covered row and with
  nobody in the picture, yielding to a background note and never above a
  warning: a refused pick, by its kind, which stands until the next act
  on the row (a pick, 지우기, a tile choice) or a change of style ("15MB보다 큰 그림은 쓸 수 없어요",
  "한 변이 4096픽셀보다 긴 그림은 쓸 수 없어요", "이 파일은 PNG나 JPEG
  그림으로 읽을 수 없어요" (for a file that cannot be read and for one that
  is not a PNG or JPEG alike), "이 그림에는 그릴 부분이 없어요", "내 그림을
  저장하지 못해서 쓰지 않았어요"); "내 그림 파일을 지우지 못했어요";
  "내 그림을 찾을 수 없어요. 다시 골라 주세요" while 내 그림 is chosen and
  none is held (the face is blurred meanwhile); and "내 그림이 얼굴을 다
  가리지 못해요", only while such a picture covers a face. A sentence
  names what was refused and its limit; none advises what picture to
  choose (the maintainer, 2026-12-15: no hint about transparent files).
- A picture with no transparency of its own covers as an opaque square;
  Garim removes no background (ADR-0030).
(Two sentences are the maintainer's own and final: "내 그림을 찾을 수 없어요.
다시 골라 주세요" and "내 그림이 얼굴을 다 가리지 못해요". The other strings
and all the English are drafts; wording to be reviewed by the maintainer.)

The style 얼굴 전체 was removed (maintainer, 2026-12-11; ADR-0015's
amendment of that day). A settings file that still says `whole-face`
reads as 모자이크, the remaining style that covers the whole region, with
one warning in the log naming the key; the window says nothing about it.
The colour row is shown under 마스크 only. The colour chosen there is
also the colour of the corner fallback of 모자이크, under every style, and
of the background effect's backdrop when its picture cannot be drawn;
there is no second place to choose it. It is NOT the colour of the
whole-frame solid cover, nor of the solid frame that stands in for "the
last covered frame held still": both are pure black, whatever is chosen
here (maintainer, 2026-12-14: "검은색으로", "순수검정"; ADR-0004's
amendment of that day).

THE MASK'S SHAPE (maintainer, 2026-12-13: "UI에서 마스크 선택기능도
추가해야 하잖아", sketched as "ㅇㅇ|ㅇㅇㅇㅇㅇ": the shape first, the
colours after). The mask has two shapes, chosen by the two buttons at the
start of the 마스크 색 row. A shape has NO NAME anywhere a user reads:
nothing is painted for the chosen shape and no visible string changes
with it (maintainer, 2026-12-13: "마스크 디자인 명칭 따로 부르지 말고
첫번째 두번째 그냥 선택되겠금 하자"). Each button shows a small outline
of its shape, painted by the control (no asset file). Each shape
button is round, a swatch's size, with the swatch's 1 px
`stroke-neutral-weak` edge, on both buttons whether chosen or not
(maintainer, 2026-12-14: "버튼에 동그라미 회색 테두리 넣자"); the edge
is not a mark of choice and not the focus ring, which is round here as
a swatch's. The drawing inside identifies the button and stays clear of
the tick badge; the edge is decoration. For a screen
reader the two buttons are a group of their own, named as its visible
title, "마스크 종류" ("Mask type", a draft; it was "마스크 모양" until
2026-12-14: one string for what is seen and what is read aloud), with
the items "첫 번째" / "두 번째" ("First" / "Second"); the swatches'
group is "마스크 색상" ("Mask colour", a draft). The cost of no names, stated: a
screen-reader user learns that there are two shapes and which is chosen,
not what either looks like; a sighted user gets the tick and the preview,
no text. The title names the group, never a shape. The choice is stored (`mask-shape` = `first` | `second`: the
file's words are ordinals too; a file without the key, or with another
value, reads as the first, the shape every Garim drew before the choice
existed; an unknown value gives one warning that names the key and not
the value). Changing the shape while Garim sends rebuilds the cover as a
colour change does: no frame goes out bare and none is neutral for it; a
standing picture ends and a held frame is dropped (ADR-0025's amendment
"one shape per frame"). The buttons do not wrap focus at the group's
end and have no tooltip (the window has none). (Strings and outlines
are drafts; wording to be reviewed by the maintainer.)

The chosen item is marked with a tick and never with a ring, the same way
everywhere:

- a colour swatch has the tick in its centre (dark on light colours, white
  on 블루 and 블랙);
- an emoji tile, a mask-shape button and a background picture have an
  orange tick badge
  (`bg-brand-solid`, white tick) on the top right corner, with a 2px white
  edge so the badge stays readable on any picture.

The ring is kept for keyboard focus only (section 8), so focus and
selection never look alike.

A choice changes the picture at once. It is written to the settings file
once it has stood for half a second, when the window is hidden to the
tray, and when Garim quits. If the file cannot be written, the choice
still holds for this run, the failure is logged once, and the write is
tried again at the next choice, the next hide or the quit; the window
shows no message for it (Firefox waits 500 ms before it writes its
preferences, `Preferences.cpp`).

The four segments of 가리는 방식 have equal widths on one line (measured
on the control's 388 px track, 2026-12-13: each label has 79 px of room
and the widest, 모자이크, needs 55.3). A label
that does not fit its segment is cut with an ellipsis; its full text
remains its name for screen readers (libadwaita, GTK). The shipped
languages' labels fit uncut. An emoji choice is the emoji's picture drawn
bare at the swatches' size and spacing (emoji-mart, GTK's emoji chooser);
the chosen one carries the tick badge at its top right corner,
overhanging the corner so that it does not cover the face. The dark tick
on a light swatch is the same dark in both themes (maintainer,
2026-12-02).

When 배경 is 이미지, the right end of its label row shows "이미지 바꾸기",
which opens the background picker (4.4). The first time, the first default
image is used at once; after that the last choice is reused. The picker
opened from here returns here with the keyboard focus on that link, by the
same rule as on Settings (section 7, the picture line: when the ring is
drawn, and when nothing is focused).

The 배경 row as first built (ADR-0028; entered by the coordinator on
2026-12-12 from the UI lane's closed design; wording to be reviewed by
the maintainer). A choice is stored and reaches the running loop at once.
이미지 draws the installation's whole-frame picture, or the solid cover
colour when there is none; "이미지 바꾸기" comes with the picker's slice.

Once at each start, before the window shows, Garim reads the background
model's file and compares its hash (ADR-0019); a missing or changed file
is not an error of the start. When the file is missing or changed, and in
a start without an installation:

- 흐림 and 이미지 cannot be chosen: a click does nothing, the arrow keys
  step over them (so a stored 이미지 can still reach 그대로 by keys), and
  assistive technology hears them as disabled. GTK, Qt and Chromium skip
  a disabled radio in the same way.
- A stored 흐림 or 이미지 stays chosen and in force; the strip's "cannot
  run" note says what is sent. The user can leave it for 그대로 and cannot
  return until the installation is repaired.
- A refused segment that is not chosen is dimmed (the disabled text
  colour). One that is chosen keeps its selection fill with the muted
  text colour, as libadwaita's flat buttons dim a checked one less: it
  names the effect still in force. In the dark theme that muted text
  differs little from an ordinary chosen segment's; there the refusal
  reads from the dimmed neighbours and the sentence.
- The reason stands at the right end of the 배경 label row, on one line,
  never wrapped, using the row's remaining width, so no height changes:
  "설치 파일에 문제가 있어요. 다시 설치해 주세요" / "Installation problem.
  Install Garim again." The window has no tooltips and gains none for
  this. Each disabled segment's accessible description is the fuller
  sentence: "배경 효과에 필요한 파일이 없거나 손상됐어요. Garim을 다시
  설치해 주세요" / "A file the background effect needs is missing or
  damaged. Install Garim again."

Stated limits: the check is made at start only; with the model
unavailable and 그대로 chosen the only way back is installing again, and
the row offers no repair action.

The window in each state (the controls stay usable in all of them):

| State | Badge on the preview | Preview area |
| --- | --- | --- |
| Face covered | green, "얼굴 가리는 중 · Zoom" | live processed picture |
| Face covered, the mask style holding (ADR-0004's amendment on the health mask; the hold is on under the Mask style and no other) | green, "얼굴 가리는 중 · Zoom" | the picture that is sent, with a neutral strip that cannot be closed. While the last picture stands still: "지금은 마스크를 씌울 수 없어서 마지막 영상을 보내고 있어요" / "The mask can't be placed right now, so the last picture is being sent as a still". While a face is blurred instead of masked (before the hold's first mask only): "아직 마스크를 씌우지 못해서 얼굴을 흐리게 가렸어요" / "The face isn't masked yet, so it is blurred" (it gives no cause). While a face is shown without its mask (after the hold's first mask; ADR-0004's amendment of 2026-12-21), also over a picture that stands, where it replaces the still's sentence: "지금 마스크를 씌우지 못한 얼굴이 그대로 보이고 있어요" / "A face isn't masked right now, so it is showing". The row and the tray do not change for it (the maintainer, 2026-12-21: "ㄷ"). While a face is blurred and masks cannot be used at all (the landmark model could not be loaded, or its stage was closed after repeated failures): "마스크 방식을 쓸 수 없어서 얼굴을 흐리게 가렸어요" / "The Mask style can't be used, so faces are blurred" (no cause and no word that promises an end; it replaces the sentence before it in that state, also for a face that is still held, and never shows over a picture that stands). All four strings are drafts for the maintainer's wording pass, and all four are texts of the one strip on the one clock. The strip is shown once its condition has itself lasted one second, breaks shorter than one second counted as part of it, and is hidden one second after the condition was last true; a break of one second or more ends it, and the next one must last its own second. A still of a third of a second is ordinary and raises no strip. A strip appears only after its condition has lasted one second, so a short still or a retry's pause shows none. The "can't be used" sentence appears only when the landmark stage is closed: the landmarker cannot be built, a run error that closes the stage at once, or the third counted failure of its run; a run error before that sends the neutral frame, which carries no strip. A user whose window is hidden is not told that masks cannot be used (the face is blurred; the reason is only in the window): a known limit of 0.1.0, accepted by the maintainer on 2026-12-09 |
| Setup needed (camera permission) | yellow, "설정 필요" | panel, worded per system. macOS: "카메라 권한이 꺼져 있어요" · "시스템 설정에서 가림의 카메라 사용을 켜 주세요. 켠 뒤에는 가림을 종료했다가 다시 열어 주세요" · 카메라 설정 열기 (the second sentence is a draft for the maintainer's wording pass; its English: "Turn on camera access for Garim in System Settings. Then quit Garim and open it again"; macOS itself asks to quit and reopen the application after the switch is turned on, seen by the maintainer on 2026-12-03, and a reopen always works; the button opens the Camera pane of System Settings). Windows: "카메라 권한이 꺼져 있어요" · "설정에서 데스크톱 앱의 카메라 사용을 켜 주세요" · 카메라 설정 열기 (Windows has no switch for one desktop application). 카메라 설정 열기 is drawn on macOS and on Windows (#989). On Windows, after a press, when Garim's window has lost the focus and has it again over this panel, Garim tries the camera once; if access is still refused the panel returns. A hide, a minimise, another screen, or another row with no start running ends that wait; pressing again starts it anew. The picker shows the same panel and button and behaves the same. Linux: "카메라를 열 권한이 없어요" · "이 계정이 카메라를 쓸 수 있는지 확인해 주세요" (there is no permission switch for an application that is not sandboxed) |
| The system is asking for camera access (its prompt is up and not yet answered; macOS) | dark grey, "준비 중" | no picture; one sentence, which cannot be closed: "카메라 사용을 허용하면 바로 시작해요." (accepted by the maintainer on 2026-12-02; its English, "Garim starts as soon as you allow camera access", is a draft). No action. The "카메라 권한이 꺼져 있어요" panel of the row above is shown only after a refusal (macOS: the system says refused or restricted; Windows and Linux: opening the camera was refused) |
| A start found no camera listed, no loop live | "카메라 없음" / "No camera" | no picture; "연결된 카메라가 없어요. 카메라를 연결한 뒤 다시 시도를 눌러 주세요." / "No camera is connected. Connect one, then press Try again." Both strings are drafts: an interim, self-approved by the coordinator under the maintainer's delegation on 2026-12-02, in place of the sentence accepted earlier ("…카메라를 연결하면 바로 시작해요", no button), which promises a start that no arrival notice backs on Windows, that is unproven for an iPhone on macOS and only partly true on Linux; where an arrival is reported the start still happens by itself, and the accepted sentence can return on macOS once the hands-on rows show an iPhone's arrival. Not measured: whether Windows' listing is empty when its camera switch is off (the row would then say none is connected). A machine without a capture subsystem keeps the general stopped row. Action: 다시 시도. The tray: the dot glyph with the badge while a loop is wanted; resting otherwise |
| Normal camera in use | yellow, "일반 카메라 사용 중 · Zoom" | live picture with a strip along its bottom edge: "Zoom에는 얼굴이 그대로 보이고 있어요" · 바꾸는 방법 |
| Face not found (blur setting) | dark grey, "얼굴을 찾는 중 · Zoom" | blurred picture with the strip: "얼굴을 못 찾아서 영상을 흐리게 했어요" |
| Face not found (cover setting: 영상을 끄기, or the freeze with no frame to hold) | dark grey, "얼굴을 찾는 중 · Zoom" | the solid black frame with the strip: "얼굴을 못 찾아서 검은 영상을 보내고 있어요" |
| Face not found (as-is setting) | yellow, "얼굴을 찾는 중 · Zoom" | live picture with the strip: "얼굴을 못 찾아서 영상이 그대로 나가고 있어요" |
| Covering off (비활성), the picture going out | yellow, "얼굴 안 가리는 중 · Zoom" | live picture with the strip: "가리는 방식이 비활성이라 얼굴을 가리지 않고 보내고 있어요" (said of covering, not of a face being seen: it holds for a frame with nobody in it and for one blurred whole for want of a matte); the tray shows the camera glyph with this sentence |
| Covering off (비활성), nothing being sent | yellow, "얼굴 안 가리는 중" | the picture (or none) with the strip: "가리는 방식이 비활성이에요. 얼굴을 가리지 않아요" |
| Garim stopped while an application may still hold a picture sent with covering off | yellow, "멈춤" | as the row "Garim stopped while an application may still hold an as-is picture" below, which it follows in every respect; 다시 시도 there starts the loop with 비활성 still chosen, so the picture goes out uncovered again (비활성 lasts until Garim quits) |
| Inference unavailable (ONNX Runtime could not be initialised, ADR-0007) | yellow, "가리기 안 됨" | neutral frame with the strip: "얼굴 가리기를 시작하지 못해서 빈 영상을 보내고 있어요" |
| Face not found (as-is setting), nothing being sent | yellow, "얼굴을 찾는 중" | the picture (or none) with the strip: "얼굴을 못 찾았어요. 지금 설정으로는 영상이 그대로 나가요" |
| Garim stopped while an application may still hold an as-is picture | yellow, "멈춤" | no picture; strip: "가림이 멈췄어요. 회의 앱에 얼굴이 그대로 보이는 마지막 영상이 남아 있을 수 있어요" · 다시 시도, only after a start that failed (the strip still cannot be closed) |
| Stopped (the frame loop ended, went silent, or could not start) | yellow, "멈춤" | no picture; strip: "영상을 보내지 못하고 있어요" · 다시 시도, only after a start that failed or a loop that ended by itself (not while a loop is stopping or silent). When the loop was stopped because faces could not be covered (the detector could not be built, or did not detect on thirty frames in a row), the strip says "얼굴을 가릴 수 없어서 카메라를 껐어요" / "Couldn't cover faces, so the camera was turned off"; the row, the badge, 다시 시도 and the tray are the stopped row's (entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them). After a start in which Garim could not start its capture process (ADR-0032) the strip is "가림이 카메라를 열 준비를 하지 못했어요. 다시 시도하거나, 가림을 종료한 뒤 다시 열어 주세요" / "Garim couldn't get ready to open the camera. Try again, or quit Garim and open it again" · 다시 시도; it names no cause, and a loop that is running never shows it (entered by the coordinator on 2026-12-30; wording to be reviewed by the maintainer) |
| Camera cannot be opened (a start failed because the camera is busy or not found; or the running loop's camera is busy or gone, or gives no usable picture (a fault it reported, buffers that cannot be read, or pictures of a size it cannot crop to the output), and it sends the neutral frame) | yellow, "카메라 확인" | after a failed start: no picture; while running: the neutral frame. Strip: "카메라를 열 수 없어요. 다른 앱이 쓰고 있거나 연결이 끊겼어요"; for a running loop whose camera gives no usable picture its own strip (draft): "카메라에서 가림이 쓸 수 있는 영상이 오지 않아요" ("The camera isn't giving a picture Garim can use"), with no advice in it: the button is the advice. 다시 시도 after a start that failed, and on a running loop's row when that loop can reopen its camera |
| Camera format unusable (a start failed because the camera offers no picture format Garim can use) | yellow, "카메라 확인" | no picture; strip: "이 카메라의 영상 형식은 가림이 쓸 수 없어요"; action: 카메라 선택 when the camera group of Settings would be shown; none otherwise (a retry fails the same way) |
| The chosen camera cannot be found (a start that failed not-found, or a running loop whose camera is gone, while the loop's camera is the chosen one) | yellow, "카메라 확인" | strip: "고른 카메라를 찾을 수 없어요. 연결하거나 다른 카메라를 골라 주세요"; action: 카메라 선택, which opens Settings with the camera group focused. A camera that comes back starts by itself. [2026-12-27, #1002: the camera row with the "no usable picture" sentence is also shown, with 다시 시도, when a running camera has sent no picture for ten seconds and no error stands. After a press the row reads 준비 중 while the camera is opened again, and returns if still no picture comes.] A reopen under way reads 준비 중 as before. A chosen camera that is busy keeps the "cannot be opened" row with 다시 시도. Drafts (English: "Check camera"; "The camera you chose can't be found. Connect it or choose another"; "Choose camera"). The tray's sentence is the badge, as for the format row: the tray says to check the camera; the window says which. |
| Covering could not start (a start failed because face detection could not start; the camera was not opened) | yellow, "가리기 안 됨" | no picture; strip: "얼굴 가리기를 시작하지 못했어요. 카메라는 켜지 않았어요" · 다시 시도, only after a start that failed |
| Starting | dark grey, "준비 중" | no picture |
| Setup needed (Garim Camera missing) | yellow, "설정 필요" | live picture |
| Garim Camera cannot be fed (it is listed, but the connection failed or stopped; ADR-0023) | yellow, "연결 안 됨" | live picture with the strip: "Garim Camera에 영상을 보내지 못하고 있어요. 회의 앱에는 나가지 않아요". [2026-12-27, #136: the row is also shown when Garim Camera has refused every frame Garim sent for two seconds and an application may be reading it (a reader is counted, the count is unknown, or a reader's start is still waited for). Refusals shorter than that, and single dropped frames, change nothing: the reader keeps the last frame it took. With no application reading Garim Camera, refused frames change nothing in the window or the tray: nobody is being sent a picture. While another program feeds Garim Camera its own row stays, and a camera or model fault's row comes before this one. A send that fails with the camera present reads 준비 중 from the next frame (the pass of the failure itself can still read the row before). While Garim waits for the camera extension's set-up state at a start (at most 30 seconds), the row that was shown is kept.] |
| Another program feeds Garim Camera (ADR-0011) | yellow, "다른 프로그램 영상" | live picture with the strip: "다른 프로그램이 Garim Camera에 영상을 보내고 있어요. 가림의 영상이 아니에요" · 안내 닫기 |
| Nobody in the picture | dark grey, "사람 없음 · Zoom" | live picture |
| Neutral frame going out (start-up, device change, an error; a running loop standing on a capture error reads the camera row for busy, not found and no usable picture, and the permission row for permission) | dark grey, "준비 중 · Zoom" | the neutral frame |

While the window shows a live picture its badge and strip are that
picture's, whether or not an application reads Garim Camera ("준비 중",
"얼굴을 찾는 중" with the setting's sentence, "얼굴 가리는 중"); the badge
names an application only when one may be reading. "쉬는 중 / Resting" and
"미리보기 중 / Previewing" are the tray's words, not rows of the window. (Entered by the coordinator on
2026-12-08 under the maintainer's delegation; wording to be reviewed by
them.)

Capture errors while a loop runs (#974, 2026-12-26; issue #142; entered by
the coordinator from the UI lane's words; wording to be reviewed by the
maintainer). A capture error that stands (busy, not found, format not
offered, other) reads 카메라 확인 on the camera row over the neutral
frame; a covered row can stay for the one or two pairs planned before
the error plus the window's next pass, and from then on the composed
frame is neutral and the camera row shows. A STATED LIMIT OF 0.1.0: a
running loop whose camera delivers nothing and reports no error reads
준비 중 for as long as that lasts, in the window and the tray, with the
neutral frame going out and no button. With no application reading Garim
Camera, closing the window to the tray and opening it again ends that
loop and starts a new one (read, not run). While an application reads
Garim Camera the loop is the reader's and nothing in the window recovers
it; choosing the same camera again does nothing; choosing another camera
and then the first again, or the application letting go of Garim Camera,
is expected to recover and was not checked. A row of its own for it was
planned and shelved (never seen as a standing state; it needs two bounds
above the measured start of about 5.8 s, a fact of its own and a tray
decision).

A chosen setting that is not in effect (Windows; #952, #954; entered by
the coordinator on 2026-12-24 from the UI lane's design; drafts, wording
to be reviewed by the maintainer). While Garim cannot confirm its icon is
in the system tray, the loop is handed the default in place of 비활성 and
of "show as is" (`privacy-invariants.md`). After one unbroken second of an
unconfirmed icon the strip says why, on two rows only:

- "Face covered", with 비활성 chosen: "가리는 방식이 비활성이지만, 가림
  아이콘이 시스템 트레이에 있는지 확인되지 않는 동안에는 적용되지 않아요"
  / "Cover style is Off, but that isn't in effect while Garim can't
  confirm its icon is in the system tray". Its place in the strip: after
  the background note, the mask note and the own picture's two notes
  about the cover (covers little; missing), ahead of the other own-picture
  notes, the update sentence and the guide.
- "Face not found (blur setting)", with "show as is" chosen: "얼굴을 못
  찾았어요. 가림 아이콘이 시스템 트레이에 있는지 확인되지 않는 동안에는
  영상을 흐리게 해요" / "No face found. The picture stays blurred while
  Garim can't confirm its icon is in the system tray", after a background
  note.

The sentences say "not in effect", never that faces are covered: beside a
face left without its mask after the hold's first mask, or a face that
does not count, "covered" could be false. "System tray" / "시스템
트레이" is Windows 11's own name in Settings and Microsoft's style guide
(Windows 10's Settings says 알림 영역: a stated cost). Stated limits: on
the other face-lost rows the slot's short sentence stands alone; right
after the icon is lost the slot can say "not in effect" while the row
still says faces are sent uncovered, until the first covered frame; the
strip can outlast the icon's return by one pass; the sentences were seen
in tests only (the guest has no camera, so no loop starts there); 125 %
scale and a Korean Windows were not run. On macOS and Linux nothing is
replaced and none of this shows.

The background effect's notes (ADR-0028; entered by the coordinator on
2026-12-11 from the UI lane's design of the window's status slice;
wording to be reviewed by the maintainer). A note applies when the stored
effect is 흐림 or 이미지, the frame is a live one (not a standing
picture), and either no pair has been composed with a matte available
for more than one second of capture time while the background stage is
open ("getting ready"), or the stage is closed or a run was declared hung
and no matte applies ("cannot run"). The one-second wait counts every
pair composed with a matte available, whether or not the transport took
its frame; a pair that is skipped or too old, one for which no frame was
composed, and a neutral frame count as one without. Whether a matte was
available is read from the picture the pass took; a pass that took none
(the window hidden, or on Windows drawn but reported not shown) reads the
last frame the driver took (#968, 2026-12-25; until then the status's
flag, written only for a sent frame, was read, and with nothing reading
Garim Camera the note could lag the picture). A note ends one second after its condition last
held, so one frame with a matte does not flash it off; a standing picture
clears it at once. A note is not shown in a pass whose frame holds a face
left without its mask (#958, 2026-12-24): the picture on screen decides
when one is held, the last sent frame's flags when none is; the note's
one-second hold keeps its timing underneath, so a whole-blurred frame
after it has its sentence at once. Stated costs: a burst of frames with
such a face blanks the note for the burst's length, in the strip and,
window shown, the tray's sentence; and for under a second after a bare
showing the strip can keep the sentence for a face shown without its mask
over a whole-blurred picture in which every face is masked (it
over-warns). Since #963 the order is bound to what is true (the picture
shows such a face; else the background note's reason held in this pass;
else the one true last keeps the line), and that over-warning remains
only while the background model runs, where a lone frame without a
matte raises no background note. The note for a face shown without its
mask is said once such a face has shown for a second in all (showings
less than ten seconds apart are summed) and for up to a second after it
last showed (`privacy-invariants.md`, the sentence of 2026-12-25).

- It changes three rows only: "Face covered", "Nobody in the picture" and
  "Face not found (blur setting)". There the note's sentence replaces the
  row's strip, above every mask note, except the note for a face shown
  without its mask: that note comes first while the picture on screen
  shows such a face, and after it for as long as the reason for the
  background note has not been seen again since (#963, 2026-12-25); and
  above the guide (the strip is the one surface that says such a
  face shows, `privacy-invariants.md`; the tray still reads the background
  note); the row, its badge,
  the picture and the action do not change.
- Every bare-face row is untouched: its strip, its warning and the Camera
  glyph. Under "show as is" with the effect on and no matte, no bare face
  is sent (a whole-frame blur, the picture or a solid frame is), and the
  window still says one is: it over-warns, because the status cannot tell
  that case exactly (ADR-0028, corrections of 2026-12-11, item 11).
- The whole-frame covers, the freeze, the neutral and starting rows and
  the rows for a camera that is not feeding say nothing of the background.

| Note | When | Strip |
| --- | --- | --- |
| Getting ready, 흐림 | no matte yet, the stage open | "배경을 준비하고 있어서 영상 전체를 흐리게 했어요" / "The background is getting ready, so the whole picture is blurred" |
| Getting ready, 이미지 | as above, with a background image | "배경을 준비하고 있어서 배경 이미지만 보내고 있어요" / "The background is getting ready, so only the background image is being sent" |
| Getting ready, 이미지 without an image | as above, no whole-frame picture | "배경을 준비하고 있어서 단색 영상만 보내고 있어요" / "The background is getting ready, so only a solid frame is being sent" |
| Cannot run, 흐림 | the stage closed, or a run hung | "배경 효과를 쓸 수 없어서 영상 전체를 흐리게 했어요" / "The background effect can't run, so the whole picture is blurred" |
| Cannot run, 이미지 | as above, with a background image | "배경 효과를 쓸 수 없어서 배경 이미지만 보내고 있어요" / "The background effect can't run, so only the background image is being sent" |
| Cannot run, 이미지 without an image | as above, no whole-frame picture | "배경 효과를 쓸 수 없어서 단색 영상만 보내고 있어요" / "The background effect can't run, so only a solid frame is being sent" |

The sentences avoid "나가고 있어요" / "going out", the bare-face line's
words. Stated limits: the "cannot run" note can trail the stage's closing
by up to the matte's bound; each note stays one second after its
condition ends; for that second, under 이미지, the strip can still say
"only the background image" while frames with the person go out. A change
of the stored effect clears a note at once, and a new loop starts without
the previous loop's note.

Reopening the camera of a running loop (entered on the maintainer's word
of 2026-12-02 to proceed; wording to be reviewed by them):

- The row for a camera that cannot be opened ("카메라 확인") has 다시 시도
  also while the loop runs, where the camera can be reopened inside a
  running loop (macOS, Windows and Linux).
- A running loop whose camera gives no usable picture shows its row at
  once. Nothing reopens such a camera by itself: it recovers by 다시 시도,
  by an unplug and a replug (the unplug turns the standing error into
  "not found", and the arrival then reopens), or by leaving the main
  screen and returning. On Windows a press does nothing inside the four
  seconds of warm-up after a reopen that has had neither a frame nor an
  error, and a reopen whose drain does not end within ten seconds is
  final: only a new loop recovers. A running loop whose pictures have no
  centred crop to the output size is such a camera too: a reopen chooses
  the format again.
- After a press the row reads 준비 중 (neutral, no button) until the camera
  answers: the picture returns, or the row and its button return (after
  about four seconds with no answer, or at once when the system reports an
  error). The Starting row is therefore also shown while a running loop's
  camera is being reopened; while the system is still starting the device
  (for instance a camera another program holds) this can last as long as
  that takes; the loop sends neutral frames throughout and the tray shows
  the hollow mask.
- During a reopen the badge is the plain 준비 중: it does not name the
  reading application, as the camera row it replaces did not.

While the system is asking (entered on the maintainer's word of 2026-12-02
to proceed; wording to be reviewed by them): the tray reads 준비 중 with the
hollow mask. With the window not shown, an answer given to the prompt
starts nothing until the window is wanted again or a reader wants a loop,
so the tray keeps the hollow mask until then, also after a refusal. If the
answer lands in the instant a start is returning, the window can show the
refused panel for one turn of the keeper before the camera starts. A stated
limit: the sentence promises a start once the user allows; if the system's
prompt is ever lost (not answered and not shown again), Garim's later
requests only re-read the status and do not ask again, so the row can stay
with no way forward from the window. Whether that state can last is an open
question of the capture side (its task C3c); until it is answered the row
is not proven for it.

When the window cannot be opened on Windows (the drawing surface cannot be
made; issue #262), a system message box says so ("가림 창을 열 수 없어서
Garim Camera로 카메라 영상을 보낼 수 없어요. 이 컴퓨터의 그래픽 드라이버를
업데이트하면 해결될 수 있어요.", a draft; English: "Garim can't open its
window, so Garim Camera can't send your camera's picture. Updating this
computer's graphics driver may fix it."), only where somebody can see it,
and Garim then ends as before. The window is drawn with OpenGL 2.0 or later
from the graphics driver and has no other path: in a virtual machine
without 3D acceleration, and possibly over Remote Desktop, the window does
not open and nothing of Garim runs (found at the rehearsal of 2026-12-09;
a known limit of 0.1.0).

While the tray's menu is open, the icon and the menu's first line are not
updated on Windows: the menu is tracked on the thread that also updates
them, and nothing of it runs until the menu closes (measured on the
tray's code in a windowless example, 2026-12-02: four due updates skipped
while a menu was held open for 20 s). A change of state in that time, a
bare face being sent included, shows when the menu is closed. The camera
loop is on another thread and goes on. On macOS this has not been
measured (the window library's loop is built to keep turning while a menu
is tracked, so the icon is expected to go on updating; whether an open
menu's line is redrawn is not known). A stated limit, entered on the
maintainer's word of 2026-12-02 to proceed; to be reviewed by them.

Messages about the picture go in the strip on the preview, never in a
banner that pushes the layout down.

### 4.1 First run: two focused screens and one sentence, in the same window

Until setup is done the window shows a setup view in steps 1 and 2
(Garim Camera, then camera access), instead of the preview and the
controls; step 3 is one sentence in the
preview's strip (see the rules below).
Each screen of steps 1 and 2 has, top to bottom: a progress bar, the
step label ("1단계", "2단계"), one headline, one sentence, one visual
(in 0.1.0 the mask glyph, on every screen of both steps),
and one full-width button at the bottom in the accent colour (three of
step 1's screens have no button, see the rules below). It is not a
separate wizard: the
view is computed at every launch from facts (camera permission, Garim
Camera), so there is nothing to resume for steps 1 and 2; one value is
stored for the end of step 3 (`guide = done`). The same view is the repair
screen when Garim Camera goes missing later.

The visual is meant to be, on step 1's install screen (the screen that
opens the guide), an illustration (a bare face becoming a masked face)
together with the thing the user has to operate, the System Settings
switch; step 1's other screens keep the mask glyph; step 2 has no
illustration of its own (the system's prompt follows its button). 0.1.0 draws neither; what it shows in their
place is in the rules below.

| Step | Headline and sentence (ko / en) | Action |
| --- | --- | --- |
| 1 (macOS) | "이제 마스크를 직접 쓰지 않아도 돼요" · macOS 15 and later: "먼저 Garim Camera를 설치해 주세요. 시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 Garim Camera를 켜면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요." · macOS 14: "먼저 Garim Camera를 설치해 주세요. 시스템 설정의 개인정보 보호 및 보안 > 보안에서 Garim Camera를 허용하면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요." / "No need to put on a mask yourself" · macOS 15 and later: "First, install Garim Camera. Turn it on in System Settings > General > Login Items & Extensions > Camera Extensions to finish. A "blocked" alert is fine." · macOS 14: "First, install Garim Camera. Allow it in System Settings > Privacy & Security > Security to finish. A "blocked" alert is fine." The macOS 14 Korean sentence and all the English are drafts for the maintainer's wording pass. (Wording changed on 2026-12-09 on the maintainer's word; entered by the coordinator.) The visual is a drawn picture of the Settings path and the switch, one per macOS version the macOS lane names. | 시스템 설정 열기 / Open System Settings |
| 2 | "카메라 사용을 허용해 주세요" · "허용하면 영상 속 얼굴에 마스크를 씌워 드려요." / "Allow camera access" · "Then Garim puts a mask on your face on screen." (the English is a draft) | 시작하기 / Get started (then the OS camera prompt; Get started is a draft) |
| 3 | No screen: one sentence in the preview's strip, "회의 앱의 카메라 설정에서 Garim Camera를 골라 주세요" / "Choose Garim Camera in your meeting app's camera settings" (rules below) | the strip's close button |

The rules of the setup view (entered by the coordinator on 2026-12-08
under the maintainer's delegation; wording to be reviewed by them):

- Step 2, camera access: while step 2 is shown Garim opens no camera;
  시작하기 asks the system for camera access (the system's prompt
  follows); no loop starts and no camera opens until the setup view has
  left. A refused access leaves the setup view for the main view, whose
  permission panel says what to do.
  Step 2 is shown only where camera access has not been asked yet and no
  step of Garim Camera remains; where the system has no such question
  (Windows, Linux) or it was answered, it is not shown. Camera access
  that has not been asked never reaches the main view: when no step of
  Garim Camera remains, step 2 is shown. On macOS "not asked yet" means that
  camera access read undetermined before this process's first start
  (macOS has one value for "never asked" and "asked, not answered"). A
  Garim with no window (started by an application that reads Garim
  Camera) starts its loop as always, whatever step the guide is at.
- A refused camera permission keeps section 4's panel; the setup view
  does not repeat it. A refused access does not hide step 1: the
  permission panel appears on the main view after it. Order: Garim
  Camera, then camera permission, then the meeting app. A process that
  has looked at the system's camera devices before the extension exists
  for it does not gain Garim Camera until it is started again
  (ADR-0012), so the guide brings the extension into place before
  anything asks for the camera. (Order changed on 2026-12-09 after the
  maintainer's first install on a second Mac; entered by the
  coordinator under the maintainer's delegation; wording to be reviewed
  by them.)
- Step 1 on macOS is shown whatever the camera permission's state
  (setting the extension up needs no camera access), and follows the
  camera extension's state: not needed, not
  requested, waiting for approval, approved, or failed with a closed
  kind; further states are added as the macOS lane's design finds them
  (for instance "completes after the Mac restarts"). If macOS needs
  Garim restarted after the switch was turned on, the view says so and
  offers Quit. 시스템 설정 열기 opens System Settings at the extension's
  switch through a local settings address; it is one of the closed list
  of addresses the app may open (ADR-0007), and no web address.
- Step 1 is absent on Windows: the installer registers Garim Camera
  (ADR-0009, ADR-0019, ADR-0021; section 10 item 6), and nothing in the
  app installs it. If Garim Camera is missing later the view says to
  install Garim again. The installer's finished page does not start
  Garim: first run on Windows begins when the user opens Garim from the
  Start menu (entered by the coordinator on 2026-12-08 under the
  maintainer's delegation; wording to be reviewed by them). Step 1 is
  absent on Linux with PipeWire too.
  Without step 1 the only possible setup screen is camera access, with
  no progress bar; on Windows and Linux the system has no such question
  today, so no setup view is shown.
- Steps 1 and 2 are required and replace the preview and the controls;
  the top bar keeps Settings, Help and Close (the person stuck at a
  step is the one who needs Help; Back returns to the step, as from
  Settings).
- Step 3 is optional and replaces nothing. It is one sentence in the
  preview's strip ("회의 앱의 카메라 설정에서 Garim Camera를 골라 주세요" /
  "Choose Garim Camera in your meeting app's camera settings"), with the
  strip's close button. Closing puts it away until Garim is started
  again; nothing is stored for that. The guide ends, stored as
  `guide = done`, only when an application is seen reading Garim Camera;
  one sighting is enough, an application that opens Garim Camera only
  for a moment included. The sentence is shown on the face-covered row,
  and on the nobody row, when they have no sentence of their own; never
  while starting or preparing, never on "Garim Camera missing", never
  over a row's own sentence (entered by the coordinator on 2026-12-08
  under the maintainer's delegation; wording to be reviewed by them).
  It has no headline, no live line, no button of its own, no progress
  bar, no step label and no picture. It
  is the one strip sentence that is not about the picture (sections 3
  and 8).
- The stored value is a new key of the settings file; like every key
  there it holds no application name, path or device id.
- Known limits of 0.1.0: where the reader count is never known the
  sentence is shown at every launch until it is closed; on Windows an
  application that reads while Garim's window is hidden is not seen, so
  the guide ends only with the window open.
- The window itself asks for no loop while step 1 or 2 is shown (no
  camera runs behind a view without a picture; in step 2 this keeps the
  system's prompt behind the button). An application that reads Garim
  Camera starts the loop as always.
- In 0.1.0 step 2 shows the mask glyph large in place of the
  illustration. Step 1 shows the same glyph on each of its screens, the
  blocked and failed ones included, in the accent colour (maintainer,
  2026-12-08), and the path to the switch in words (fixed sentences per
  macOS version) in place of a drawn picture. The glyph is the tray's
  mask (a health mask seen from the front, with its two ear loops),
  drawn after the application icon's mask. A mark above the status
  text of a setup or problem view follows libadwaita's `AdwStatusPage`
  and the GNOME guidelines' placeholder pages, and Mullvad VPN's launch
  view; they differ on colour (GNOME's error icon is neutral, Mullvad
  uses a status badge), and Garim keeps the accent colour. Before the
  extension's first answer the window shows a checking frame: the setup
  frame with one sentence, no button, and no camera. The sentence is
  "Garim Camera를 준비하고 있어요. 잠시만 기다려 주세요." ("Getting Garim
  Camera ready. One moment."); while this run has replaced the installed
  Garim Camera (an update) and the camera has not yet stayed listed, it is
  "업데이트를 마무리하고 있어요. 잠시만 기다려 주세요." ("Finishing the
  update. One moment."); for about the first third of a second of such a
  start the first sentence shows before the second. On the checking
  frame and on the "finding" frame a ring turns once the wait has lasted
  a second (24 px, a three-quarter ring, one turn a second; under the
  system's "Reduce motion" one turn in two seconds, not still: a
  stationary indicator reads as a stalled app); it is not exposed to
  assistive technology, the sentence being the frame's status. (The
  maintainer, 2026-12-10: "스피너 하나 돌아가면 어때", and "좋아" to the
  sentences.) If nothing settles within
  30 seconds after the camera system may start (the host's launch step
  has ended and Garim Camera is in place, or the driver cannot say;
  ADR-0012; before that the checking frame stands with no limit of the
  window's, and the driver's own bounds end it), the main view takes over and
  says what its start finds; when the wait runs out and camera access
  has not been asked, step 2 is shown, with no progress bar (the old
  order, as the fallback of a state that never settles). After the first answer an unsettled state
  keeps the main view and holds the "Garim Camera missing" row back:
  the window keeps the row and the picture it would show with the
  camera present, without the first-run sentence, so a moment in which
  the camera is not listed never takes a working preview away.
- While the extension's state is unsettled right after a setup step
  and this process has already looked at the camera devices (the user
  has just switched the extension on; the system takes up to
  15 seconds to list the camera or to say that Garim must be
  restarted), the window stays on the checking frame and starts no
  loop, so the camera does not come on and then get taken away. A
  window that was showing its preview keeps it.
- Step 1's screens follow the state the macOS lane's handle reports:

  | When | Headline · sentence (ko) | Button |
  | --- | --- | --- |
  | Not installed yet | "이제 마스크를 직접 쓰지 않아도 돼요" · macOS 15 and later: "먼저 Garim Camera를 설치해 주세요. 시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 Garim Camera를 켜면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요." · macOS 14 (a draft): "먼저 Garim Camera를 설치해 주세요. 시스템 설정의 개인정보 보호 및 보안 > 보안에서 Garim Camera를 허용하면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요." | 시스템 설정 열기 |
  | Installed, switched off or awaiting approval | "Garim Camera가 아직 꺼져 있어요" · 15 and later: "시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 켜 주세요." · 14: "시스템 설정의 개인정보 보호 및 보안 > 보안에서 허용해 주세요." | 시스템 설정 열기 |
  | Switched on, but this Garim cannot see the camera, and Garim may not restart itself just now | "가림을 다시 시작해 주세요" · "Garim Camera는 켜졌어요. 가림을 다시 시작하면 돼요." | 다시 시작 |
  | A Garim that restarted itself and still cannot see the camera, macOS 15 and later, first | "Garim Camera를 아직 찾지 못했어요" · "가림을 다시 시작했어요. 시스템 설정에서 Garim Camera를 껐다가 다시 켜 주세요." | 시스템 설정 열기 |
  | The same, once this Garim has seen Garim Camera switched off, and whenever the screen returns after that | "가림을 종료한 뒤 다시 열어 주세요" · "그래도 Garim Camera를 찾지 못하면 Mac을 다시 시작해 주세요." | 가림 종료 |
  | The same on macOS 14 (not measured on 14) | "Garim Camera를 아직 찾지 못했어요" · "가림을 종료한 뒤 다시 열어 주세요. 그래도 찾지 못하면 Mac을 다시 시작해 주세요." | 가림 종료 |
  | The restart could not be made | "가림을 다시 시작해 주세요" · "가림을 다시 시작하지 못했어요. 가림을 종료한 뒤 다시 열어 주세요." | 가림 종료 |
  | Completes after a restart of the Mac | "Mac을 다시 시작해 주세요" · "다시 시작하면 Garim Camera 설치가 끝나요." | none |
  | Garim does not run from the Applications folder | "가림을 응용 프로그램 폴더로 옮겨 주세요" · "옮긴 뒤 가림을 다시 열면 Garim Camera를 설치할 수 있어요." | 가림 종료 |
  | Blocked by an administrator's policy | "이 Mac에서는 설치할 수 없어요" · "관리자가 Garim Camera 설치를 막아 두었어요." | none |
  | Any other failure | "Garim Camera를 설치하지 못했어요" · "다시 시도해도 안 되면 가림을 다시 설치해 주세요." | 다시 시도 |
  | Switched on in this run, Garim is finding the camera | "Garim Camera를 찾고 있어요" · "Garim Camera가 켜졌어요. 가림이 찾을 때까지 잠시만 기다려 주세요." (English: "Finding Garim Camera" · "Garim Camera is on. Give Garim a moment to find it.") | none |
  | The extension's state could not be read | "Garim Camera의 상태를 확인하지 못했어요" · "잠시 뒤에 다시 시도해 주세요." (English: "Couldn't check Garim Camera" · "Try again in a moment.") | 다시 시도 (reads the state again; it does not ask to install) |

  The four strings of the last two rows are drafts for the maintainer's
  wording pass.

  The three rows of a Garim that restarted itself and still cannot see
  the camera (entered by the coordinator on 2026-12-16; ADR-0012's
  amendment of that day; every string a draft for the maintainer's
  wording pass). This state is what a user meets when macOS has not
  started a replaced camera extension, a fault of the system that Garim
  cannot cure, and also whenever the camera stays unlisted for another
  reason: the words claim no cause. Quitting and opening Garim alone,
  which this screen asked for until then, does not help in that case.
  So the user is led through what does, one sentence and one action at
  a time (section 1): first to switch Garim Camera off and on, the
  button opening System Settings at the extension's switch; while it is
  off the guide shows the still-off screen, and when it is on again and
  this Garim still cannot see the camera, the second row, which asks to
  quit and open Garim and names the Mac's restart as what is left. The
  second row is shown only after this Garim has SEEN the extension
  switched off, never because the button was pressed or the window came
  back to the front (the hosts read for this advance on an observed
  state, none on a press). On macOS 14 the settings page offers no such
  switch as far as is known (not measured on 14), so the screen starts
  at the second step under the first headline. Help's section "목록에
  Garim Camera가 없어요" carries the same cure in two paragraphs, on
  macOS only, and the last resort beyond the Mac's restart: remove Garim
  Camera in System Settings, restart the Mac, open Garim and install
  Garim Camera again (one public report needed that; whether System
  Settings offers the removal is not measured here). Switching Garim
  Camera off takes it from every app that is using it, and Help says so.

  The screens "restart the Mac", "an administrator has blocked it" and
  "finding" have no button; every other screen has one. 시스템 설정 열기 is one
  label on the install screen, the still-off screen and the first of
  the three rows above (where, as on the still-off screen, it opens
  System Settings at once): on the
  install screen the button asks the system to install Garim Camera,
  and the window opens System Settings when the system reports that
  approval is awaited (about a tenth of a second later); on the
  still-off screen it opens System Settings at once. A request that
  fails at once opens nothing. Not built in 0.1.0: the notice for an
  update whose new copy the system refused while the old copy still
  serves. Not measured: the macOS 14 address and sentences; macOS 15
  (the newer address is measured on 26.6.2 only); the newer address
  when no extension is installed yet.
- "Finding" is shown while the driver reports that Garim Camera is being
  found: the extension came into place in this process after its launch
  step had ended and before the process looked at the camera devices (a
  first approval; a copy switched on in System Settings while Garim
  waited). It has no button and no action. It normally ends within 2 to
  3 seconds (the longest ordinary one about 25 seconds), and by the
  driver's own bound within 30 seconds; the driver then reports what is
  true: Garim Camera listed (the guide goes on), "reopen Garim", "state
  unreadable", or not known (the checking frame, whose own 30-second
  limit then starts afresh). As a second line, the window stops showing
  "finding" 45 seconds after it first read that state (shown or not;
  time on other screens before does not count), as the checking frame
  gives way: to step 2 if camera access was never asked, else to the
  main view, which says what its start finds.
- "State unreadable" is shown when the system did not answer about the
  extension's state three times running (reads about 5 seconds apart);
  the camera system has then been allowed to start without knowing the
  state. It is shown only while Garim Camera is not listed. Its 다시
  시도 is that same read: never a request to install, and it never
  opens System Settings.
- On macOS, while the window shows a setup frame on its main screen, is
  not hidden, and the camera system may not yet start, the window asks
  the driver to read the extension's state again every 5 seconds
  (never on Windows or Linux, and never once the camera system may
  start). In that time the checking frame's
  30-second limit and "finding"'s 45 seconds do not run, so a user who
  stays on "install" or "switch it on" for minutes loses nothing.
- While Garim Camera is not in place Garim opens no camera of any kind
  (ADR-0012). A stated limit: with Garim's window closed to the tray, a
  later switch-on is noticed only by the system's own notice (macOS 15.1
  and later; not established for a camera extension) or when the window
  is shown again; opening Garim's window once is the remedy.
  (Entered by the coordinator on 2026-12-09 from the two lanes' designs;
  wording to be reviewed by the maintainer.)
- The progress bar has two segments, one per step, the reached ones in
  the brand orange (the design system's "step progress"); it shows on
  step 1 while the system has the driver step and Garim Camera is not
  listed, and on step 2 as 2 of 2 (both segments reached) only when the
  system has the driver step and Garim Camera is listed; otherwise step
  2 shows none (the wait for Garim Camera's state ran out; or the
  extension reads approved and this process does not list the camera
  yet: a later "reopen Garim" screen would read 1 of 2, and the bar
  must not run backwards).
  (Entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them.)
- Garim restarts itself, once (macOS; ADR-0012's amendment of
  2026-12-10; the maintainer, that day: "자동으로 꺼졌다 켜지게", and
  "가가 나을 것 같네" to the restart without a wait before it). When the
  driver reports "switched on, but this Garim cannot see the camera",
  Garim restarts itself with no press while its window shows its main
  screen (not Settings, an info screen or Help), is not hidden to the tray and
  not minimised, the frontmost application is neither System Settings
  nor the system's password dialog (if the frontmost application cannot
  be read, not on that pass), no loop of this Garim is running or
  stopping, nothing in Settings is unsaved, and this Garim is not itself
  a restarted one and has not tried before. A loop of this Garim that
  has not stopped within five seconds fails the restart without a
  launch: the row "the restart could not be made". The checking frame stands meanwhile and the
  tray reads 준비 중; the window is hidden at the restart and a new one
  opens at the default place (Garim stores no window position), in
  front only if Garim's window had the focus. Otherwise the row "may not
  restart itself just now" stands with its button, which does the same
  without waiting for those two conditions and also with a Settings
  choice unsaved, and the rule fires by itself when the condition clears (after a first
  approval: when System Settings is no longer in front). A restarted
  Garim never restarts itself again. While a restart is under way the
  tray's Open, Settings and Help do nothing, and two tray icons can show
  for a moment.
  What a user sees after an update that replaced Garim Camera, started
  as an app: the checking frame with the update sentence and the ring
  for about five seconds, the window goes, a new window with the
  ordinary sentence for under a second, the main view: about six to
  seven seconds from the start (expected from the design; measured at
  the third rehearsal). A meeting app reading Garim Camera in those
  seconds shows the camera extension's own picture, as on any start.
  After a PRESSED update that left the camera extension as it was: the
  new version's window, in front.
  After an UNATTENDED update (ADR-0029, amendment of 2026-12-17) the
  user sees none of this on macOS: Garim starts with no window and
  stays in the menu bar (elsewhere, or with no tray, the window opens
  as in any start); its window appears, without taking the focus, only when Garim
  has something to tell (the restart rule asks, gives up or failed; the
  camera is still missing after the restart; the camera's set-up needs
  the user). That nothing shows for an instant is looked at by a person
  at the real screen before the release that first carries it
  (`docs/release.md`).
  (Entered by the coordinator on 2026-12-10; wording to be reviewed by
  the maintainer.)
- Known debts of this wording (accepted for 0.1.0): the first screen is
  also the repair screen, so someone whose Garim Camera was removed
  later reads the opening line and "먼저" again; a screen reader
  announces only the headline, which no longer names the action (the
  body's first sentence does); two paths never show the opening line
  (the access step alone after the wait ran out; Garim Camera in place
  and access never asked).
- "Where do I choose?" comes with Help: its section on choosing the
  camera also says which camera to choose in a browser.
- Nothing in the app installs Garim Camera, so the setup view runs no
  self-test after an install and registers nothing; the self-test and
  the registration of what starts Garim on demand (ADR-0012) belong to
  the Windows installer and to the macOS lane's work.
- The macOS camera purpose string is the one the host ships: "가림이 카메라
  영상에서 얼굴을 찾아 가린 뒤 Garim Camera로 내보내요." (`i18n/ko/macos.ftl`).
  An earlier draft, "얼굴에 마스크를 씌우려면 카메라가 필요해요.", is listed
  beside it for the maintainer's wording pass.
- Not in first run: welcome screen, preferences, notification permission,
  camera picker, per-app tabs, exam-software note (Help).

### 4.2 Just-in-time help (in the setup view or under the top bar)

| Situation | Text (ko) | Action |
| --- | --- | --- |
| macOS: back in Garim, switch still off | "Garim Camera가 아직 꺼져 있어요. {경로}에서 켜 주세요." | 시스템 설정 열기 |
| 30 s after install, nothing connected (not in 0.1.0: the guide strip of step 3 already says to choose Garim Camera, Help's section on a missing Garim Camera holds this sentence, and a timed row needs its own design: when "after install" starts, what "nothing connected" means while no app is open; entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them) | "목록에 Garim Camera가 없으면 회의 앱을 완전히 껐다가 다시 열어 주세요." | 앱별 위치 보기 |
| Camera permission off | section 4's permission panel itself; the setup view does not repeat it | 카메라 설정 열기 |
| No face for 3 s in preview (not in 0.1.0: the row's own strip already explains the picture; entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them) | "얼굴을 찾고 있어요. 화면을 정면으로 보고 얼굴 쪽을 밝게 해 주세요." | — |
| Linux, Zoom/Chrome | "Zoom과 Chrome에서는 추가 설치를 해야 Garim Camera가 보여요. Firefox에서는 바로 돼요." | 추가 설치 안내 |
| First window close after setup (once) (not in 0.1.0: "once" would need a second stored key) | "가림은 트레이에서 기다리다가 회의 앱이 Garim Camera를 쓰면 켜져요." | — |

앱별 위치 보기 and 추가 설치 안내 open Help at a section (not in 0.1.0, with their rows). There is no row for a
cancelled Windows prompt or a missing administrator right: on Windows the
installer registers Garim Camera, and nothing in the app installs it
(4.1). (Entered by the coordinator on 2026-12-08 under the maintainer's
delegation; wording to be reviewed by them.)

### 4.3 One window design on every operating system

There is no separate title bar. The top bar is the title bar: it carries the
app name, the Settings and Help buttons and the platform's window controls,
and dragging it moves the window. The window has the same rounded corners
(12 px) and the same content on macOS, Windows and Linux.

| Platform | Top bar, left to right | Closing the window |
| --- | --- | --- |
| macOS | the three system window buttons, app name, Settings, Help | Hides the window; Garim stays in the menu bar |
| Windows, Linux | app name, Settings, Help, Close (×) | Hides the window to the tray (Windows: built by #618 on 2026-12-24; while the tray's icon is not known to be there a close quits, as below). On Linux no tray is built, and closing quits Garim (found on 2026-12-22: this row said "minimises instead", which the code never did; Linux is paused and its behaviour is not changed here). Where a close quits and an application is known to be reading Garim Camera, the close asks first, as Quit does (section 5); a minimised or hidden window is shown for the question |

[2026-12-24: the departure below ended with #618. On Windows a close
hides the window to the tray while the tray's icon is known to be in the
notification area, and quits while it is not (Explorer gone, a refused
show or check, and before the window has first said the icon is there):
a hidden Garim always had an icon when it hid. "Known to be there" means
the system's shell holds the icon: one in the overflow counts, and Garim
cannot tell whether the user can see or reach it. A close reads the
value of an earlier pass, so a loss can be up to about half a second
late. An icon lost WHILE the window is hidden leaves no icon to reopen
it until Explorer returns (6.3 s in the guest); a second start of Garim
shows the window. A hidden window's settings are replaced whatever the
tray says (`privacy-invariants.md`). A reader's use starts no loop on
Windows yet (#622) [later that day: it does, with #622: while the
window is hidden, the tray's icon known to be there and the session not
locked, an application that opens Garim Camera starts the loop, under
the replaced settings]. Where the tray library was refused an add it does
not tell Garim: presence then stays unknown until Garim is started
again. Seen in the Windows 11 ARM64 guest on the x64 build; not tried: a
hung Explorer, Windows 10, a real PC.]
On Windows, until Garim can know that its icon is in the notification area
(the tray's second step), closing the window quits although a tray exists;
macOS is unaffected. A temporary departure from the row above (the
maintainer's entry of 2026-12-02), self-approved by the coordinator under
their delegation and listed for them: the tray library answers that an
icon was built even when Windows refused it, so hiding the window could
leave Garim running with nothing on screen. Until 2026-12-22 the window's
close quit also while an application read Garim Camera, while Quit in the
tray was refused then: two ways out that differed, left with the
maintainer. Both now ask the same question (section 5; decided by the
coordinator on 2026-12-22 under the maintainer's standing word of
2026-12-21, and told to them that day; pull request #912).

Until the tray exists (track A4's tray task), closing the window quits
Garim on every system, so the camera is certainly off and a new launch
opens the window; the table above takes effect with the tray, and the
Linux case without a tray host is decided with it (maintainer,
2026-12-02). A hidden window cannot be brought back without a tray on
Linux: winit 0.30 cannot hide a window on Wayland. On macOS opening
Garim again (Finder, Spotlight, `open`) shows a hidden window on the
main screen and brings a visible or minimised one forward.

- macOS: the system draws its three buttons inside the top bar (transparent
  title bar, full-size content); Garim does not draw its own.
  Command-W (⌘ and no other modifier) closes the window as the red button
  does, on every screen: it hides to the tray, and quits where no tray
  exists, asking first as the close does. While a dialog is open it does
  nothing.
- Windows and Linux: the window is undecorated and Garim draws only the
  close button. There is no minimise or maximise button; the window is not
  resizable in width.
- The same rule holds on every screen: on macOS the top bar starts after
  the window buttons, on Windows and Linux it ends with the close button.
- Fonts, colours and metrics are the same on every platform (Pretendard JP is
  bundled).
- To settle when the window is built (needs an ADR with the window code):
  macOS decides its own corner radius, so 12 px may not be reachable there;
  Windows 10 does not round undecorated windows and Linux rounding and
  shadow depend on the compositor, so both need a transparent window with
  corners drawn by Garim; an undecorated window must still be movable by
  keyboard and reachable by screen readers.

### 4.4 Background picker (배경 이미지)

A screen in the same window, like Settings: back arrow and the title
"배경 이미지", the live preview on top, and under it a four-column grid.

- 24 default pictures ship with Garim (`assets/backgrounds/`, ADR-0031):
  generated images, in the order of the table below, two of a kind side
  by side; the first, 따뜻한 거실, is the first default. Then the user's
  own images, then a "내 사진" tile that opens the system file dialog.
- Choosing a tile applies it at once and the preview shows it; there is no
  confirm button. The back arrow returns to the main window.
- The selected tile has the orange tick badge on its top right corner
  (section 4) and no ring. Tiles have names for screen readers; no
  captions are drawn.
- A user's own image shows a remove button on hover and on keyboard focus.
  Garim keeps a copy of chosen images in its config directory and nothing
  else: camera frames are never stored (invariant 4).
- The grid scrolls under the preview, which stays in place, when its
  rows do not fit. Page Up and Page Down move the cursor by the rows in
  view; Home and End move it to the first and the last picture (on every
  system; on macOS this departs from the system's document keys, which
  only scroll). The chosen picture is in view when the screen opens.
  At the default 420 × 588 window the grid's area is 277.75 points high:
  four whole rows and about two thirds of a fifth (measured on
  2026-12-20 with a temporary test of the layout, not kept, in every
  state of the main view; the warning row and the strip are drawn over
  the preview and take no height). Nothing keeps a part of a row in
  view: the window can be made taller, and a reopening with the chosen
  picture below the first view puts its row at the area's lower edge.

The default pictures, in order. The names are drafts for the
maintainer's wording pass; they are read by screen readers only, since
no caption is drawn. No stem or name calls a picture a photograph (사진)
or drawn, and the licence screen says that the pictures are generated
(ADR-0031). A stored name that is no longer a default reads the first.

| # | Stem | ko | en |
| --- | --- | --- | --- |
| 1 | `warm-living` | 따뜻한 거실 | Warm living room |
| 2 | `cool-living` | 시원한 거실 | Cool living room |
| 3 | `warm-desk` | 따뜻한 서재 | Warm study |
| 4 | `blue-desk` | 파란 서재 | Blue study |
| 5 | `warm-cafe` | 따뜻한 카페 | Warm café |
| 6 | `arch-cafe` | 아치 벽 카페 | Café with an arch |
| 7 | `forest-window` | 숲이 보이는 창 | Window onto a forest |
| 8 | `misty-lake` | 안개 낀 호수 | Misty lake |
| 9 | `hanok-day` | 낮의 한옥 | Hanok room by day |
| 10 | `hanok-dusk` | 해 질 녘 한옥 | Hanok room at dusk |
| 11 | `cream-wall` | 크림색 벽 | Cream wall |
| 12 | `green-wall` | 초록 벽 | Green wall |
| 13 | `blush-room` | 연분홍 방 | Blush room |
| 14 | `lilac-lake` | 연보라 호수 | Lilac lake |
| 15 | `flat-coral` | 산호색 방 | Coral room |
| 16 | `flat-blue` | 하늘색 방 | Sky-blue room |
| 17 | `night-amber` | 밤의 도시, 주황 불빛 | City at night, amber lights |
| 18 | `night-violet` | 밤의 도시, 보라 불빛 | City at night, violet lights |
| 19 | `pastel-glow` | 파스텔 빛 | Pastel glow |
| 20 | `layered-waves` | 겹겹 물결 무늬 | Layered-wave pattern |
| 21 | `low-poly-room` | 로우폴리 방 | Low-poly room |
| 22 | `pixel-room` | 픽셀 방 | Pixel room |
| 23 | `space-window` | 우주선 창 | Spaceship window |
| 24 | `underwater-window` | 바닷속 창 | Underwater window |

The picker as first built (ADR-0028; entered by the coordinator on
2026-12-12 from the UI lane's closed design; every string a draft for
the maintainer's wording pass). Where it differs from the list above,
this is what the product does until the later slices:

- The way in: when 배경 is 이미지, the background model is usable and
  the pictures are loaded, the right end of the 배경 label line shows
  "이미지 바꾸기" / "Change image": text in the strong text colour
  followed by the window's navigation chevron (always shown, never on
  hover only), with a faint hover fill, the focus ring, the pointing-hand
  cursor and the link role. The plain names and the refusal's sentence
  that stand in the same place on other rows never carry a chevron. Its
  hit area is the right half of the label line (about 190 × 19 px; under
  WCAG 2.5.8's 24 px, passing by its spacing exception); in keyboard
  order it comes before the row's segments. With the model unusable the
  refusal's sentence stands there instead, never both. Precedent:
  libadwaita's preferences group has a header suffix for a control that
  concerns the whole group, drawn flat in the normal text colour;
  Material's text button and WinUI's hyperlink button use accent-coloured
  text instead, not followed here because the palette has no accent that
  is readable as 14 px text and none is added for this; the chevron is
  how this window, Apple's and GNOME's settings mark a move to another
  level.
- The screen: the back arrow returns to where the screen was opened from
  (the main window; Settings when it is opened from Settings, a later
  slice: Apple's guidelines, libadwaita's navigation stack and
  Microsoft's back button all return to the previous place); the preview is
  the main view's own, with its badge, strip and bare-face warning, and
  the strip's buttons work; the screen counts as the main view for the
  camera's demand (Settings, its info screens and Help end it as before); any setup
  step sends the window to the main screen; the Settings shortcut is not
  offered on it.
- The grid: the 24 default pictures of the table above, in four columns,
  scrolling under the fixed preview as the list above says. No own
  images and no "내 사진" tile yet.
- Keys: the grid is one tab stop. The arrow keys move a cursor by one
  tile or one row, Page Up and Page Down by the rows in view, Home and
  End go to the first and the last picture, nothing wraps (24
  pictures are six rows: at the default window four whole rows and
  about two thirds of the fifth are in view; the sixth is out of view);
  Enter, Space or a click applies the tile under the cursor at once.
  Arrows alone choose nothing: a choice changes what others see, and the
  WAI-ARIA practice is that selection does not follow focus when a
  selection has a cost (GNOME's wallpaper chooser applies on activation
  too). For assistive technology it is a list box: the cursor is its
  active descendant and the applied tile is the selected one.
- Accessible names: those of the table above, in both languages.
- A chosen picture shows in the preview within about one frame's time;
  the old one stands meanwhile (the decode and the fit run off the
  loop). Thumbnails appear over about a third of a second at the first
  opening with nine pictures; not measured with 24 (one thumbnail is
  made per pass, so it takes 24 passes where it took nine).
- Choosing another picture while one is in use rebuilds the cover like
  any change of settings and so drops every kept frame: under "the last
  covered frame held still" the output falls to the solid cover until a
  face is found again, and under the health-mask style a face whose
  picture stood is blurred instead, or, after the hold's first mask,
  shown as the frame is.

Stated limits: with the model unusable the 배경 row offers no link (Settings
no longer has a way to the picker since 2026-12-14, so the picture cannot
be changed then); with the
pictures not loaded the link is not offered; a loop that is starting while a pick is being installed can
draw the solid fill (the black frame for the whole-frame cover; the mask
colour behind the person for the background effect), with the status
saying "image", for at most about
one frame after it starts (a running loop never does); a pick that fails
in any way (the decode, the fit, a worker that cannot start or panics)
puts the choice back to the picture in use with one warning and is not
tried again by itself; what a screen reader says as the cursor moves has
not been verified by an agent. The grid shows that it scrolls as the
window's other scrolling screens do (Settings, Help, the information
screens): by the scroll bar, which is drawn only while the pointer is
over the grid and not on a key's scroll, and by whatever part of a row
the grid's height happens to cut; no rule keeps a cut row in view, and
a keyboard user learns of more rows by moving into them (the cursor's
tile is brought into view).

### 4.5 The update notice (Windows)

Before Garim starts Setup without a press (ADR-0029's amendment of
2026-12-21), it says so on the main screen. (Entered by the coordinator
on 2026-12-21 from the UI lane's closed design; the sentences are drafts
for the maintainer's wording review. Open with the maintainer: the
row's place under the badge; their yes was to a row at the preview's top
edge, which is where the badge is.)

- **Where.** The main screen, Windows only. One row drawn over the
  preview, 8 pt under the status badge, as wide as the preview, on the
  bottom strips' own band (white text, the on-band button), four corners
  rounded. 60 pt high at today's sizes: 27.5 % of the preview, from 18 %
  to 46 % of its height. It never covers the badge, a strip at the
  preview's bottom edge or a panel of the preview, and is drawn only
  when it has room above the strip (the tallest strip leaves 37 pt of
  picture between). The window's height and layout do not change: the
  main screen has 30.75 pt of free height, less than a row beside the
  preview needs.
- **What it says.** "{version} 버전을 곧 설치해요." / "Installing
  {version} in a moment." and one button, "이 버전 건너뛰기" / "Skip
  this version". One row only: with "10.12.123" the English sentence and
  button leave 11.8 pt to spare at the preview's width (the Korean
  61.7), so a longer English text does not fit.
- **When.** At most once per showing of the window (hidden to shown),
  decided at that showing's first drawn pass with the input focus, and
  only if that pass shows the main screen and: 자동 업데이트 is on; a
  release build in its installed place; a Setup file ready; no Setup of
  this Garim running; the version is not the stored one and the stored
  value can be read; the count of readers is known, fresh and zero; the
  window is not minimised; the session is not locked; none of Garim's
  own dialogs is open; the preview shows no panel. A start of Garim
  whose window is first drawn with the focus raises none (nothing is
  ready then: the first check comes 30 seconds in); a window shown at a
  start without the focus keeps its chance until it is first drawn with
  the focus. Not again in the same showing once it was broken.
- **How long.** 8 seconds of time in which the row was actually drawn;
  every condition is asked at every step, and when one fails the row
  goes and nothing is stored.
- **What follows.** At 8 seconds the version is stored and Setup is
  started as a press starts it (Windows' own prompt follows). "Skip this
  version" stores the version and starts nothing. A press of Install on
  the Version screen during the notice starts Setup at once.
- **Assistive technology and keyboard.** The sentence is a label
  announced politely, as a strip's text is; focus is not moved to the
  row; the button is named by its text and sits in the tab order after
  the bar's controls and before the strip's control.
- **Cost.** For those 8 seconds the user cannot check their own face in
  the preview under the row; the badge above and the strip below still
  tell; nothing of what is sent changes.
- **When the announced install did not happen (#927).** When an install
  Garim announced by its notice did not happen and Garim still runs, the
  strip under the picture says that the update was not installed, until
  the user closes it or the Version screen has shown its line for that
  version to a focused, unlocked window; nothing of it is stored. The
  strip's sentence has the strip's close and the shape of `state-strip-
  cannot-update`; it is not shown while a ready file of another version
  stands, and a lasting note of the picture keeps it off the strip for the
  run. On the Version screen the refused and the not-installed line stand
  only beside the version they are of; a version that could not be
  recorded before Garim's own start reads as not installed, with 지금 설치.
  (Worded by the UI lane; entered by the coordinator on 2026-12-23;
  strings are drafts; wording to be reviewed by the maintainer.)
- **The Version screen's line for a downloaded update (#936).** On Windows
  the Version screen's line for a downloaded update names the press first
  and, only where Garim would start that version by itself, the attempt at
  the next opening of its window; for a version already tried or skipped,
  and after a failed fetch of one, it names the press alone. (Worded by
  the UI lane; entered by the coordinator on 2026-12-23; strings are
  drafts; wording to be reviewed by the maintainer.)

### 4.6 A copy that cannot update itself (macOS)

A release Garim that does not run from `/Applications/Garim.app` goes
on covering with the installed Garim Camera and says that it cannot
update itself (ADR-0012's amendment of 2026-12-21; the alternatives and
the precedent against are there). It is such a copy when macOS runs it
from the disk image, or from a random read-only place because it was
copied by anything but a drag in Finder, or under another name or in
another folder. (Entered by the coordinator on 2026-12-21 from the UI
lane's closed design; the sentences are drafts for the maintainer's
wording review.)

- **The strip** (`state-strip-cannot-update`), in the preview's strip:
  "이 가림은 스스로 업데이트할 수 없어요. 설정의 버전 화면에서 방법을 볼 수
  있어요" / "This copy of Garim can't update itself. Settings, then
  Version, says what to do" (no final full stop, as every two-sentence
  strip). Shown while the install place was read and is not
  `/Applications/Garim.app`, on the rows "face covered" and "nobody",
  after the background's, the mask's and the own-cover's notes and
  before the guide (one strip at a time; a note about the picture comes
  first); not while a program reads Garim Camera; cleared, as the guide
  is, while the picture is held. Its close puts it away for the run.
  It has a close and no button.
- **Where it is not shown.** The place is read only on a Mac that is
  offered the update and whose check of its own signature passed, so a
  bare executable, a development bundle and an Intel Mac show nothing.
  The tray says nothing.
- **The Version screen's line** stands always while the rule holds
  (7.1).
- **Windows** already tells: a copy outside its installed place says on
  its Version screen that it does not check by itself (7.1); nothing
  changes there.
- **Limits.** A user who closes the strip, or for whom another strip
  lasts, sees only the Version line. A Garim at
  `/Applications/Garim.app` that its user cannot write also never
  updates and says so only when a newer version is found.

## 5. Tray menu (native, all platforms)

State sentence (disabled item) · 가리는 방식 ▸ · 가림 열기 · 설정 · 도움말 ·
가림 종료.

도움말 is added with the Help screen. 가리는 방식 ▸ is not in 0.1.0.
(Entered by the coordinator on 2026-12-08 under the maintainer's
delegation; wording to be reviewed by them.)

On Linux without a tray host, a one-time note says the app list opens
Garim. A quit that would cut a reading application asks first (2026-12-22,
pull request #912; until then Quit in the tray was refused with one
button, and the dialog closed by itself). While an application is known to
be reading Garim Camera and Garim's loop is running or starting, Quit in
the tray, a window close that quits (Command-W included), and the set-up
screens' buttons that quit (on the restart, still-missing,
move-to-Applications and restart-failed screens) show the window (a hidden
or minimised one is shown and restored; the close is cancelled) and ask in a dialog inside the window [2026-12-28, #1004: while the question stands and an application may still be reading Garim Camera, Garim's window is kept above other applications' windows so that the question is seen; it returns to its ordinary level as soon as the question is answered or dismissed, the window is hidden, or no application reads Garim Camera any more]: "가림을 종료할까요?" /
"Quit Garim?", with the sentence "Zoom에서 Garim Camera를 쓰고 있어요. 가림을
종료하면 그 앱에 내 비디오가 더는 나가지 않아요." / "Zoom is using Garim
Camera. If you quit Garim, that app no longer gets your video." (the app's
name filled in; "어떤 앱에서" / "An app" when it is not known). Two buttons:
"가림 계속 쓰기" / "Keep using Garim", which has the focus (Enter, Escape
and a click beside the dialog do this) and changes nothing, a pending
install press included; and "그래도 종료" / "Quit anyway", which can be
pressed only 500 ms after the start of the frame that FOLLOWS the first
frame in which the dialog was drawn in a focused window; until then it is
disabled and takes no keyboard focus; the dialog appears at once, without a
fade (pull request #916, 2026-12-22: before it the half second ran from
the clock of the first pass that drew the dialog, ahead of its paint, so on
a slow renderer the button could be live the moment it was first seen:
found in the Windows row of #912). A double click is refused; if the window
loses the focus the question stays and the count starts over when it
returns (Firefox's prompts count from load and focus; Chromium's autofill
popup appears without an animation and counts 500 ms from its first paint:
read at source 2026-12-22). Limits: a frame handed to the system is not
proof that it is on the screen; a focused window that is fully covered runs
no frame; on macOS the system's own appearing animation of a re-shown
window falls inside the delay. "Quit anyway" quits through the same
stop as any quit: the camera is closed and the reading application gets
Garim Camera's own "not running" picture, never a bare frame. The dialog
stays until it is answered or the window is hidden; it does not close when
the application stops reading. The five strings are drafts for the
maintainer's wording review. Not asked: when the count is not known (the
quit goes ahead, as before); a close that only hides; after an install's
hand-over; Command-Q and the Dock's Quit on macOS (the system's own quit).
The automatic restart never asks and never quits while a reader is known;
a pressed "Restart Garim" with a reader asks the quit question, and after
"Quit anyway" the user opens Garim again. The state strip and any
bare-face warning stay as they are. Precedent (read at source on
2026-12-22; the UI lane's note `close-while-reading-precedents`): OBS,
Mumble, SimpleScreenRecorder and HandBrake confirm a quit that would cut
active work and let it through; none refuses outright; Microsoft's,
Apple's and GNOME's guidance ask for a safe default and specific button
titles (they disagree on whether the safe choice is the default: Garim
follows Microsoft and GNOME).

## 6. Notice of the normal camera

Decided by the maintainer on 2026-12-01 (option (c) of track A4's
question M2): no separate card window. A card in a screen corner would
need per-system window code (`unsafe` on macOS), cannot be shown on
Wayland and is not read by screen readers in the UI toolkit; an
operating-system notification needs a permission and can be switched off.

- When a meeting app starts using a video device other than Garim Camera,
  Garim says so in two places: the state "Normal camera in use" of
  section 4 (the yellow badge, and the strip along the preview's bottom
  edge: "Zoom에는 얼굴이 그대로 보이고 있어요" · 바꾸는 방법), and the tray
  icon, which shows the warning glyph and whose tooltip carries the same
  sentence. No sound, neutral colours. The strip lies on the preview and
  never pushes the layout down (section 4).
- The strip also has 안내 닫기 ("Close message"). When Garim Camera is not installed yet the
  strip reads "Garim Camera 설치가 아직 안 끝났어요" with 설치 계속하기.
- 바꾸는 방법 and 설치 계속하기 are not in 0.1.0: both depend on knowing
  that a meeting app reads the normal camera, which 0.1.0 does not
  report. (Entered by the coordinator on 2026-12-08 under the
  maintainer's delegation; wording to be reviewed by them.)
- With the window closed only the tray shows it; clicking the tray icon
  opens the window with the strip.
- Closing the strip hides the sentence for that application until it
  stops using the normal camera; the next time it starts, the strip
  is back (Garim sees devices in use, not meetings). The yellow badge
  and the tray's glyph and tooltip stay while the strip is closed.
  Only this strip, the "another program feeds Garim Camera" strip and
  the first-run sentence of section 4.1 can be closed (entered by the
  coordinator on 2026-12-08 under the maintainer's delegation; wording
  to be reviewed by them); a strip that says a bare face is shown or sent
  cannot, and neither can the mask style's strip of section 4 (the
  last picture stands, a face is blurred instead of masked, or a face is
  shown without its mask). A per-app "do not notify" list is added to Settings only if
  users ask.
- The monitor observes device state only; it never opens another device.
- The monitor runs only while Garim runs (ADR-0012). By default Garim
  starts when Garim Camera is read and quits afterwards, so a meeting on
  the normal camera raises no notice unless "가림을 트레이에 계속 두기" is on.

## 7. Settings (one screen)

A band separates the groups (maintainer, 2026-12-14: "구분선 1px 이거
하라는게 아니라 ui 컴포넌트중에 굵은 구분선 있잖아 그거 하자구"): 8 px
high, the list's full width, filled with `bg-layer-basement`, between
one group and the next and before the four info rows (one band before
the four, none between them: they are one group); none above the
first group, none after the last, none inside a group. SEED has no
8 px divider component; this is the way its documentation gives
(`daangn/seed-design`, branch `dev` at 07b0ddaa, the Divider page:
"8px Divider는 존재하지 않습니다. Basement Layer 위에 Default Layer를
올리고 그 사이에 간격을 두는 방식으로 구현해주세요."). In the dark
theme the band is black on the layer's #16171b.

| Setting | Values |
| --- | --- |
| 카메라 (a select, see "The select" under this table; the first group; shown when the list of cameras has more than one camera, or a chosen camera is stored, once a list was made; hidden otherwise and before any list made since the camera system could start exists) | 기본 카메라 (default; "기본 카메라 (<name>)" when the list tells which camera a default start would open) / each listed camera by its name (cut to 64 characters; " (2)", " (3)" after a repeated name; a camera whose name draws nothing (empty, or only spaces or control characters) is listed as `settings-camera-unnamed`, "이름 없는 카메라" / "Unnamed camera" (drafts; #1027), numbered like any repeated name; the stored name is the system's own, which may be empty, and the label is display only; a camera whose id or name is longer than 512 bytes is not offered, since it could not be read back from the file) / when the stored camera is not in the list, its stored name with "· 연결되지 않음", selected. The choice is stored at once. The camera in use changes when the next loop starts: with no application reading Garim Camera, when the main screen is shown again; with one reading, about five seconds after it has stopped, if the main screen is shown then (the preview shows the preparing state for the length of a start), or else when the main screen is next shown. While a video app keeps the loop the camera in use does not change; then a note under the group: "지금 쓰는 카메라는 화상 앱이 연결을 끝낸 뒤에 바뀌어요". |
| 영상에서 얼굴을 못 찾을 때 | Four options, each with a description under its name (the maintainer's names and sentences, 2026-12-14; accepted Korean text; English drafts): 영상 전체를 흐리게 하기 (default): "얼굴을 찾을 수 없으면 전체를 강하게 흐리게 만들어요." / 영상을 끄기: "얼굴을 찾을 수 없으면 영상 통째로 검은색으로 바꿔요." (a solid black frame; it has no rows under it) / 마지막 장면에서 멈추기: "너무 옆을 보는 등 얼굴 가리기가 안 되는 상황일 때는 얼굴이 마지막으로 가려졌던 장면으로 잠시 멈춰요." (their sentence alone; it does not state the option's limit: ADR-0004) / 그대로 보여주기: "얼굴을 찾을 수 없어도 지금 영상 그대로 나가요." Choosing 그대로 보여주기 asks first (7.0), and the confirmation keeps its own explicit text. No note stands under the group (two were removed on the maintainer's word of 2026-12-14: "잠깐 놓친 정도면 계속 가려 둬요." and "마스크는 하관을 가려 줘요."), except, while covering is 비활성: "가리는 방식이 비활성인 동안에는 쓰이지 않아요" (kept; their "응"). The names until 2026-12-14 were 화면 전체를 강하게 흐리기, 화면 전체를 가리기 and 마지막 화면에서 멈추기. |
| 가리는 범위 | 넉넉하게 (default) / 딱 맞게 / 아주 넉넉하게 |
| 성능 | 자동 (default) / 배터리 절약 / 고화질 |
| Language (the group's title is the English word in every window language, with a globe mark before it: the maintainer's choice of 2026-12-14; a select, see "The select" under this table) | 시스템 언어 따르기 (default, first) / each shipped language by its own name, the same in every window language, in the code-point order of those names: "Deutsch", "English", "한국어" (the shipped languages are the directories under `i18n/`; since 2026-12-29, #1052; entered by the coordinator; wording to be reviewed by the maintainer). The pseudo locale is never listed. The stored value is the language's tag; a value that is not a shipped language reads as the system's choice. A change applies the next time Garim opens: no string of the running window changes, and while the stored choice gives another language than the running one the note "다음에 가림을 열 때 바뀌어요." is shown under the group |
| 가림을 트레이에 계속 두기 | off (default): Garim starts when an app reads Garim Camera and quits 30 s after the last one leaves, unless the user started it or opened its window. On: Garim starts at login and stays; registered only once Garim Camera is installed (ADR-0012) |
| Garim Camera | status ("정상 작동 중") · 고치기 · 제거 (disabled while an app is connected) |
| 자동 업데이트 (macOS and Windows; after 언어) | 켜기 (default) / 끄기; "Automatic updates": "On" / "Off". While on, Garim asks about once a day whether a newer version exists (7.1; ADR-0029). The key `auto-update` is read and written on every system and has an effect on macOS and, in a release build that runs from its installed place, on Windows; on Linux it has none. On Windows, in a release build that runs from its installed place, the row carries one sentence, drawn as the settings list's note: "가림이 새 버전을 스스로 받아요. 창을 열면 알려 드린 뒤 Windows에 설치를 요청해요." / "Garim downloads new versions by itself. When you open its window it says so, then asks Windows to install." (id `settings-auto-update-windows`; a draft), and what follows is in 4.5. (Entered by the coordinator on 2026-12-13; the Windows part on 2026-12-21; wording to be reviewed by the maintainer.) |
| 가림을 만든 이유 | opens its screen (7.1); a chevron at its right |
| 만든이 | opens its screen (7.1); a chevron |
| 버전 | opens its screen (7.1); the version at its right, then the chevron |
| 오픈소스 라이선스 | a link that opens the licence screen of 7.1 (a chevron, the link role, the pointer cursor, a Tab stop, as the first two rows); at its right `GPL-3.0-or-later`; under it, as plain muted text, the licence sentence and the copyright line of 7.1 |

**The select** (the language group; one design on every system). A field
that shows the chosen entry with a down chevron at its right; a click, or
Down, Up, Enter or Space on the focused field, opens a list of the entries
with the highlight on the chosen one and changes nothing. The list opens
below the field, above it when the field is low in the window, never
outside the window.

| Where | Key | What it does |
| --- | --- | --- |
| closed field | Down, Up, Enter, Space | opens the list, highlight on the chosen entry |
| open list | Down, Up | moves the highlight; stops at the ends |
| open list | Home, End | highlight to the first, the last entry |
| open list | Enter, Space | chooses the highlighted entry and closes |
| open list | Escape | closes without choosing; the window does not go back a screen |
| open list | Tab | closes without choosing and moves the focus on |

On the closed field Home, End, Left and Right do nothing, and no arrow
moves the focus to a neighbouring control; in the open list Left and Right
do nothing. Enter and Space act on their first press only: a held key does
not open and close the list again. After Escape has closed the list the
focus stays on the field; the next Escape drops the focus and the one
after goes back a screen, as for any focused control.

With the pointer: a click on the field opens or closes the list and gives
the field the keyboard focus (its ring shows only for keyboard use); a
click on an entry chooses it and closes; a click outside closes without
choosing; the wheel over the list scrolls the list, not the page. A list
longer than six rows scrolls, with the highlight kept in view. A disabled
select (a dialog is open) is no Tab stop and is described as disabled.

Sources disagree on arrows on the closed field and on Tab (the WAI-ARIA
select-only combobox example, WinUI, Win32); Garim opens on arrows and
cancels on Tab, because a choice here has a visible effect and is made by
an explicit act. There is no type-ahead while the list is three entries.
**The camera is a select too** (the same control; the maintainer's choice of
2026-12-14). Its entries are the camera row's values above: 기본 카메라 (named
when the list says which camera that is), each listed camera, and last a
stored camera that is not listed, as "… · 연결되지 않음". What differs from
the language select (whose rules it shares: the wrap below is the
control's, and the language's labels are simply one line today):

- A label too long for the field WRAPS: the field and the list's rows grow
  by lines and nothing is cut (the applications read keep one line with an
  end cut: Firefox, Jitsi, Microsoft's combo box guidance). Garim departs
  because the END of its labels carries what tells cameras apart or says
  one is gone: " (2)", "· 연결되지 않음", the name inside "기본 카메라 (…)".
  The list shows at most the height of six one-line rows and scrolls
  beyond it, so with rows of several lines fewer are in view.
- When the cameras change while the list is open, the list closes without
  choosing. The comparison is by which cameras the entries are (ids and
  names) and by the labels in order, not by labels alone: two cameras of
  one name returning in the other order are a change, and so is a default
  whose named camera changes. A highlight and a click are positions, and a camera
  chosen by accident opens that camera.
- For half a second after such a close, a press where the list stood
  reaches nothing, so that it cannot land on what stood under the list
  (the face-lost options, 그대로 보여주기 among them). The same holds when
  the camera group itself disappears under its open list, there over the
  field's old place too. A list the user closed leaves no such guard.
  Its side effects, accepted: for that half second the wheel does nothing
  over that rectangle; the guard has a margin of a few points, so after
  the group vanished the field's edge nearest the list is under it (after
  a change of cameras the field itself stays clickable and reopens the
  list); with a list that opened upward the top bar's back arrow can be
  under it.
  (Chromium's views ignore input on a view for the system's double-click
  interval after it is shown or moved; Firefox drops a click that comes
  before its notification delay; Garim uses a fixed 500 ms.) Known and
  left: after the group has vanished under its open list, an Escape meant
  for that list goes back to the main screen.
- Control characters in a camera's name are drawn and described as spaces.
- `카메라 선택` on the main screen opens Settings and focuses this field;
  it gives up when a listing shows no camera group.

An open list also closes when its field scrolls out of view, when the
window loses focus, under a dialog and on another screen; a click on a
field cut by the edge of Settings' list brings it into view and opens it.

- The list's edge is `stroke-neutral-contrast`, a strong 1-pt line: the
  only neutral stroke that reaches the 3:1 a boundary needs (WCAG 1.4.11)
  where the list's fill equals the page's and Garim draws no shadows.
- The list fades in over about 0.2 s (the toolkit's default for a new
  area).
- The title in English with a globe goes beyond W3C's internationalisation
  advice, which recommends the globe without text; it is the maintainer's
  decision. Each language is listed in its own name, as W3C advises.
- For a screen reader the field is a combo box labelled by the title, with
  its value and expanded state, over a list box of options. The title
  carries the language `en` in every window language but English; an entry
  carries its own language only where that differs from the window's (the
  system entry never); the combo box carries the chosen entry's language
  when that entry has one. Limit: the accessibility adapter passes a node's language
  to Windows' UI Automation but not to VoiceOver on macOS, so WCAG 3.1.2
  is not claimed for macOS.

Settings is a list in the same window: one row per setting, grouped in
blocks; rows end in a radio mark, a switch, or the current value and a
chevron.

The camera group is first because other applications put the camera
choice first among their video or device settings (OBS's capture
source, Chromium's camera page, Signal's devices section), and all of
Garim's settings concern the picture. Its list is made when Settings
opens and when a camera arrives, never on a timer; with camera access
not granted there is no list, and the group then shows only if a chosen
camera is stored, with the default item and that camera as not
connected. While Settings is open a camera that is unplugged stays
listed until Settings is opened again or another camera arrives; a pick
from it is still a valid choice, and the "cannot be found" row then
says so. What is stored: the chosen
camera's id and its listed name, in the settings file, opened only when
a camera with both is listed; choosing the default camera removes them
(ADR-0013, amendment of 2026-12-03), and the group shows whenever a
chosen camera is stored, so that way back always exists. Stated limits:
a camera's id can contain the port it is plugged into, and its listed
name can change with the system's language; in both cases the stored
camera reads as not connected and is chosen again. The group's strings
are drafts (English: "Camera", "Default camera", "Default camera
(<name>)", "· not connected", "The camera in use changes after the
video app disconnects").
A brief face loss keeps a face that counts covered under every style (a
face that does not count, 7.0, is not held): under 마스크
the briefly lost face's region is blurred, a little larger, until the
hold's first mask and left as it is after it, or the picture stands on
an earlier frame drawn with every face that counted masked, blurred or,
after the first mask, left without its mask (a face that did not count may be bare in that frame;
at most 11 seconds when that face is the only masked one,
1 second when others are masked); under the other styles the cover is
held at the predicted place and enlarged. The grace period is not a
setting.
The face-not-found setting applies while a person is in the picture
(`FaceNotFound`, ADR-0004); with nobody in the picture the scene passes
through as before.
Under 마스크, whose hold is on, the setting 마지막 장면에서 멈추기
(`settings-freeze-detail`) will usually send the solid cover instead of
a kept picture: every live covered or holding frame replaces the kept
frame, and the freeze may send only a kept frame in which every cover
region was detected in that same frame; after a brief loss the kept
frame has a held region, so the solid cover is sent (ADR-0004's
amendment of 2026-12-05, "What this costs", items 9 and 15; held by
the pipeline test
`the_freeze_under_the_default_style_sends_the_solid_cover_after_a_brief_loss_never_a_bare_face`). The detail
string's wording is on the list for the maintainer's wording pass.
(Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)

WITHDRAWN on 2026-12-14 (the maintainer chose a solid black frame and no
picture for this option, renamed 영상을 끄기; ADR-0004's amendment of that
day); kept as the record of why the choice had existed: The image choice
under 화면 전체를 가리기 existed because a plain solid
frame reads as a fault. Comparable tools show the demand: OBS's virtual
camera has one fixed placeholder, its forum has repeated requests to
replace it
([thread](https://obsproject.com/forum/threads/is-it-possible-to-change-the-obs-virtual-camera-offline-image.131163/)),
and a community plugin adds a picker for it
([obs-placeholder](https://github.com/pedanticdan/obs-placeholder)); Zoom
shows the profile picture when video is off and users ask for a custom
image there too
([community](https://community.zoom.com/meetings-2/image-when-camera-off-47336)).
The image is a whole-frame substitute like the solid frame: no pixel of the
camera picture is sent.

The list scrolls when it is taller than the window. Keyboard focus brings its group or row into view by the least scroll (a group that gains the focus, the item an arrow steps to, an info row); a pointer click does not scroll. (Entered on the maintainer's word of 2026-12-02 to proceed; wording, and the Korean of the note above, to be reviewed by them.)

### 7.0a The 가릴 화면 rows (removed)

The rows 가릴 화면 (단색 / 이미지) under the whole-frame cover option, with
their picture line and its link to the picker, existed from #692 until
2026-12-14 and were removed with the option's change to a solid black
frame (ADR-0004's amendment of that day). Settings has no way to the
picker any more; the picker is opened from the main view's link only. A
stored `face-lost-fill` is not read and is removed from the file at the
next save.

### 7.0 Choosing 그대로 보여주기

"그대로 보여주기" is the only setting under which a bare face is sent on
purpose, so it is never chosen by moving through the list. Apart from
it, a face that does not count is not covered (a face whose record was
made after a confirmed face had been detected since the start or a
capture silence (a new person, or the user's own face under a new
track id outside its held or remembered region), until it is confirmed (at least
0.3 seconds and three detections, or confirmation inherited from a
remembered place or from the region of a held confirmed face); a
capture silence does not change this for a record made before it
(`privacy-invariants.md`, `Covered`); ADR-0004's second
amendment of 2026-12-20): no status row marks it; beside a covered face it is bare
for as long as it does not count, and the window and the tray go on
saying that faces are covered; alone, the row is the face-not-found
one. Otherwise a found face is always covered, except under 마스크
after the hold's first mask; under
마스크 by its mask (nose and mouth, and the chin down to the mask's
lower edge, which may leave the chin's lower end uncovered; the eyes
stay visible by design), or, until that first mask, by a blur over its
region, or the picture stands on a frame in which it was masked or
blurred (a face that did not count may be bare in that frame); after
the first mask a face whose mask is not drawn shows as it is. Choosing it by an arrow
key, a click or an assistive action opens a confirmation; the choice
is stored and sent only by the dialog's own button. Only this
direction asks: leaving 그대로 보여주기 for another option applies at
once.

- Title: "얼굴을 못 찾으면 영상을 그대로 보여줄까요?"
- Body: "얼굴을 찾지 못하는 동안에는 얼굴이 가려지지 않은 영상이 회의
  앱에 그대로 나가요."
- On Windows (where "show as is" needs the window shown;
  `privacy-invariants.md`) the body is followed, in the same message, by:
  "가림 창을 최소화했거나, 닫아서 트레이에 둔 동안, 그리고 설정이나
  도움말, 설정에서 연 화면을 띄워 둔 동안에는 이 설정이 쓰이지 않아요.
  그때는 곧 '영상 전체를 흐리게 하기'가 대신 쓰여요." / "While Garim's
  window is minimised, is closed to the tray, or shows Settings, Help or
  a screen opened from Settings, this setting is not used: soon "Blur
  the whole picture" is used in its place." (#971, 2026-12-25; a draft,
  wording to be reviewed by the maintainer.) Help carries the same on
  Windows, after its paragraph on 비활성: "가림 창을 최소화했거나, 닫아서
  트레이에 둔 동안, 그리고 설정이나 도움말, 설정에서 연 화면을 띄워 둔
  동안에는 '그대로 보여주기'와 '비활성'이 쓰이지 않아요. 그때는 곧
  '비활성' 대신 얼굴을 가리고, '그대로 보여주기' 대신 '영상 전체를
  흐리게 하기'가 쓰여요." / "While Garim's window is minimised, is closed
  to the tray, or shows Settings, Help or a screen opened from Settings,
  "Show as is" and "Off" are not used. Soon faces are covered in place of
  "Off", and "Blur the whole picture" is used in place of "Show as is"."
  The sentences list cases in which a setting is not used and promise
  nothing about the rest (a window on another desktop or a dark display
  counts as shown; the lock is left out, since a lock that cannot be read
  is not seen); "soon" is vague on purpose. Not checked at 125 % scale or
  on a Windows machine. The sentence under the face-lost setting in
  Settings (`settings-face-lost-off-note`) is left as it is and is untrue
  there on Windows, on the side of covering.
- Buttons, in this order on every system: "가린 채로 두기", then "그대로
  보여주기". 가린 채로 두기 holds the focus when the dialog opens;
  Enter, Escape and a click outside the dialog all keep the cover.
  (Apple's and GNOME's guidance and Signal Desktop put the cancelling
  button first; Microsoft's guidance and Firefox on Windows order them
  the other way; Garim draws one window design on every system.)
- The dialog is built so that 그대로 보여주기 is not pressed by accident:
  arrow keys do nothing in it (Tab moves between the two buttons); a
  double or triple click does not confirm; the button is disabled, and
  takes no keyboard focus, until 500 ms after the start of the frame that
  follows the first frame in which the dialog was drawn in a focused
  window, and the dialog appears at once, without a fade (the same rule
  as the quit question's "Quit anyway", section 5; pull request #916)
  (Chromium ignores input on a
  new dialog's buttons for one double-click interval; Firefox disables
  the accept button of its security prompts for a delay); and the
  dialog closes, keeping the cover, when Garim's window loses focus,
  so the click that brings the window back finds no button.
- When the dialog closes, the keyboard focus returns to the 영상에서
  얼굴을 못 찾을 때 group.
- A setting already stored as 그대로 보여주기 is shown as the chosen
  option; the window's and the tray's bare-face warnings (sections 4
  and 5) say so while it is in effect, on Settings and its info screens too.

### 7.1 The info rows' screens (가림을 만든 이유, 만든이, 버전)

Until 2026-12-15 one row, 가림 정보, opened one screen, About, with all
of this. By the maintainer's request of 2026-12-14 it is four rows at the
end of Settings (the table in 7) and three screens. Each screen is a
sub-screen of Settings: the top bar with Back and the screen's title (the row's own name), the
bare-face warning strip under the bar while it applies, one scroll area.
A row opens on the first press (a held Enter does not open repeatedly).

1. **가림을 만든 이유** ("The story behind Garim"). The maker's story
   as the repository's README tells it, three paragraphs, verbatim,
   Korean in the Korean window and English in the English one, and
   nothing else. The older note the About screen carried, which stood
   under it with a heading of its own, was removed on the maintainer's
   word of 2026-12-17: it told the same story twice.
2. **만든이.** In this order: a row 이름 ("Name") with the name in ONE
   form in both languages, as the maintainer wrote it on 2026-12-14
   (the Korean name with its Latin form in brackets; this replaces the
   form of 2026-12-09, which showed one or the other by language); a row
   닉네임 ("Nickname") with the nickname; the sentence "웹사이트와
   응용프로그램 개발, 컨설팅을 하고 있어요. 개발 문의는 언제든
   환영해요."; then three address rows, each a name at the left and the
   address in full at the right: GitHub (`github.com/ndotcom`), 홈페이지
   (`netwalk.me`) and 이메일 (the e-mail address). (libadwaita labels a link row by a name and shows the address only in
   a tooltip; KDE shows an application's own homepage and bug address in
   full, and for people uses named buttons with the address in a tooltip.
   Garim keeps the address in full: it can be read and typed elsewhere
   on Linux, where nothing opens.)
3. **버전.** The 버전 row with the update check of ADR-0026 (below); with
   no update key compiled in, the plain row with the version.
   On Windows only, one more row in this group, after the update rows
   (after the plain version row where no update key is compiled in): the
   log folder's row (ADR-0032; the log file of #1083). One sentence in
   the screen's body text, "가림은 무엇을 했는지 시간과 함께 기록해요.
   사진은 들어가지 않아요. 문제를 알릴 때 이 폴더의 파일이 도움이 돼요."
   ("Garim keeps a log of what it did, with times and no pictures. If you
   report a problem, the files in this folder help."), and one link-style
   button, "로그 폴더 열기" ("Open the log folder"), which opens
   `%LOCALAPPDATA%\garim\logs` in Explorer, and only when that path is
   an existing directory. macOS and Linux write no log file and show no
   such row. (Entered by the coordinator on 2026-12-29 for slice LOG-2;
   wording to be reviewed by the maintainer.)

The fourth row's texts, in Settings under 오픈소스 라이선스: its value
GPL-3.0-or-later (the workspace's own licence field), and under it one
sentence, the same on every system: "가림은 GNU General Public License
버전 3 또는 그 이후 버전으로 배포되고, 보증은 없어요. 가림에 포함된 다른
구성 요소는 각자의 라이선스를 따라요." ("Garim is released under the GNU
General Public License, version 3 or later, and comes with no warranty.
The parts it includes keep their own licences.")

Both are drafts. Under it one more
muted line of plain text, the same on every system and in both
languages, not a link: `Copyright © 2026 Netwalk Studio` (the
maintainer's text; their words of 2026-12-09: "Netwalk Studio 로 하자.
내 브랜드임"). The year is part of the text, not read from a clock; the
first release of a later year adds that year and keeps 2026 (GNU
Maintainers' guide 6.5: "Don't delete old year numbers"), together with
the macOS bundle's line. 문제 진단 is not in 0.1.0.

4. **오픈소스 라이선스** (the screen the fourth row opens). First the
   notice, two sentences: that Garim is free software under the GNU
   General Public License, version 3 or later, which anyone may share
   and change, and that it comes with no warranty; then that the parts
   below keep their own licences, that Garim's licence text comes with
   Garim, and the address where the GNU General Public License can be
   read (shown in full as text; nothing is opened). Then the copyright
   line. Then a link row, GPL 전문 보기, which opens the fifth screen
   below. Then, under the heading 가림에 들어 있는 것, one entry per
   bundled part: its name, its licence (an identifier, or for a few a
   short translated line that says more, such as "Generated with OpenAI
   image generation; GPL-3.0-or-later, to the extent they are subject to
   copyright") and, where its licence file gives one, its
   copyright line; there is no sentence on what a part is for (the
   maintainer, 2026-12-15: "그냥 라이선스만 넣어 용도까지는 과한
   내용같아"). YuNet's copyright line is shown without the e-mail address
   its licence file carries (the maintainer, the same day; the file
   itself ships whole). The Rust libraries are one entry. The entries
   are a fixed list in the program, in step with `THIRD_PARTY.md` and
   the models' cards; no file is read at run time to draw the screen,
   and the screen says nothing about where on the disk a part's licence
   text lies. Entries for parts only one system ships are shown only on
   that system. Because the screen now holds a link, it has two Tab
   stops: the link, and the stop that scrolls the text by keys (an arrow
   on a link moves the focus and scrolls nothing in this toolkit; no
   outside precedent was found for exactly this arrangement).
5. **GNU General Public License** (the screen GPL 전문 보기 opens; the
   maintainer, 2026-12-15: "오픈소스 라이선스 페이지 안에 GPL 전문보기
   넣어서 누르면 전문이 열리게까지"). The repository's `LICENSE`,
   compiled into the program: nothing is read at run time. It is drawn
   as flowing paragraphs in the window's typeface, as the FSF's own web
   edition is, not in the file's fixed lines (the window is 420 points
   wide and has no monospace face): every word in order, the header's
   three lines and the sample notices kept as lines, its headings as
   headings. The text is English in both languages, the only form of
   the licence that has effect, and the screen begins with the
   licence's own first line: no sentence of Garim's stands above it
   (the maintainer, 2026-12-15: "첫번째줄의 설명은 없어도 될 것 같아.
   바로 전문으로 시작"). The text cannot be selected or copied: the window's
   system clipboard is off; the precedents read all leave a licence
   text selectable, and switching the clipboard on is a change of its
   own. Back returns to the licence screen at the scroll position it
   had, and the focus to the link after a keyboard open and a keyboard
   Back.

**Back, and where the focus goes.** Four screens open from Settings'
last group (가림을 만든 이유, 만든이, 버전, 오픈소스 라이선스) and one
opens from a screen (the full text, from 오픈소스 라이선스). Back or
Escape on one of the four
returns to Settings at the scroll position it had. The focus returns to
the row that opened the screen, with its ring, only when the screen was
opened WITHOUT the pointer (Enter, Space or an accessibility action on
the row) AND Back came without the pointer (Escape; Enter, Space or an
accessibility action on the bar's Back). In every other case nothing is
focused, as after any pointer use. This differs from the picker's return
(4.4), which gives the focus back to what opened it on every return.
(libadwaita's navigation view restores the focused widget of the page
being left only when the focus was inside it; in this toolkit a click
focuses nothing, so that condition is "opened by keyboard"; the ring
follows the last input, as the picker's rule already says.)
Back or Escape on the full text returns to 오픈소스 라이선스 at the scroll
position it had, and the focus goes to the link GPL 전문 보기 under the
same condition (opened without the pointer and left without it); a
further Back then follows the rule above with how 오픈소스 라이선스
itself had been opened. Hiding the window, and the tray's Help or
Settings, forget both.

**A screen of text taller than its view** has nothing Tab can reach in
its body, so, when its content is taller than its view (the story always
is; 만든이 on Linux, where its rows are plain text, only in a longer text
or a smaller window than the minimum), the scroll area is itself one Tab
stop after the bar's buttons, named by
the screen's title, with a focus ring at its edge. While it has the
focus: Down and Up scroll by a line of the body text; Page Down, Page Up,
Space and Shift+Space by a view less one line; Home and End to the ends;
Left and Right do nothing, and no arrow moves the focus off it. A click
on the text neither gives nor takes its focus; the wheel scrolls as
before. (ACT rule 0ssw9k and axe-core's
`scrollable-region-focusable`; Chrome 132 makes a scroller without
focusable children focusable.) The 버전 screen needs none: at the
window's minimum size its whole block is in view with the button; when
the button takes the keyboard focus its block is brought into view with
it (which does something only in a window smaller than the minimum), and
nothing scrolls when a result arrives.

**After a screen is opened by pointer**, for 500 ms a pointer press on
the screen's body does nothing: the second click of a double click on a
row would otherwise press what lies under it on the new screen: an
address row on 만든이 (the case that occurs at the window's real sizes),
and 지금 확인 on 버전 (a network check nobody asked for) in a window
smaller than the minimum (at every size the window can have, that click
lands on no control of the 버전 screen). What is dropped: a click whose
press came inside the 500 ms, whenever it is released, and a key or
accessibility action that falls in the very pass of such a release. Keys
and accessibility actions are otherwise not held back; a screen opened by
keyboard has no such wait; the bar's Back is never held back; the guard
is forgotten at every screen change and when the window is hidden. (Chromium's views ignore input on a
view for the system's double-click interval after it is shown; the same
fixed value as the camera select's guard in 7.)

- The update check (ADR-0026, ADR-0029; Garim downloads and installs
  nothing; on macOS, and on Windows in a release build that runs from
  its installed place, it also checks by itself about once a day while
  the setting 자동 업데이트 is on, see below and 4.5; on Linux, and on
  any other Windows copy, only a press checks). At the end of the 버전 row stands one button,
  지금 확인 ("Check now"); one press makes one check. Under the row, the
  sentence that is also the button's accessible description: "누르면
  GitHub에 새 버전이 있는지 한 번 물어봐요. 이때 GitHub와 인증서를 확인해
  주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를
  묻는지를 알 수 있어요." ("Pressing this asks GitHub once whether a newer
  version exists. GitHub and the services that vouch for its certificate
  can see this computer's IP address, and the network's name service can
  see which site is asked.") On macOS, while 자동 업데이트 is on and the
  check of Garim's own signature at start has passed or is still
  pending, the sentence is instead: "가림은 하루에 한 번쯤 GitHub에 새
  버전이 있는지 물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이
  컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를 묻는지를 알
  수 있어요. 설정에서 끌 수 있어요." ("Garim asks GitHub about once a day
  whether a newer version exists. GitHub and the services that vouch for
  its certificate can see this computer's IP address, and the network's
  name service can see which site is asked. You can turn this off in
  Settings."). While it is on and that check did not pass (every
  development build), the first sentence stands and under it one plain
  line, information and not a warning (no colour, no badge): "이 가림은
  스스로 확인하지 않아요." ("This copy of Garim does not check by
  itself."). The check by itself, while those three hold (macOS,
  the setting on, the check at start passed): about 30 seconds after the
  window's first pass (when the check at start is still pending then,
  as soon as it has passed), then one in each following 24-hour window at a
  moment drawn inside it; nothing is stored, so every start asks once; a
  press before the due moment does not move it, but any check, a pressed
  one too, that finishes while the day's check is due takes that day's;
  a failed one waits for the next day; turning the setting off stops it
  at once (a check already running finishes); turning it on asks at
  once only if the day's check is still owed, and never adds one to a
  day that had its check. A build with no update key has no schedule and
  no row (ADR-0029). (Entered by the coordinator on
  2026-12-13; drafts for the maintainer's wording pass.) Under it one result line, announced politely:
  while the check runs "새 버전을 확인하고 있어요…" ("Checking for
  updates…"), the button disabled, no cancel; then "최신 버전이에요"
  ("You have the latest version"), or "새 버전이 나왔어요: <x.y.z>
  (<date>)" ("A new version is available: <x.y.z> (<date>)"; the number
  stands after the sentence, since a Korean particle on it would have to
  change with the last digit; the date is the release's, as the signed
  file gives it), or "확인하지 못했어요" ("Could
  not check"), or, where a release file whose signature verified cannot be
  read by this Garim (its `format`, or its `min_reader` above this
  version; #993), "이 가림은 업데이트 정보를 읽기에는 너무 오래됐어요.
  릴리스 페이지를 확인해 주세요." ("This Garim is too old to read the
  update details. See the releases page."; a draft for the maintainer's
  wording pass), with the releases row under it. While an install state
  stands (a version found earlier in the run is offered, being fetched,
  ready or failed), that state's own line and controls are shown as
  after any failed check, and this sentence is not. With a newer version,
  or under that sentence, a link row appears in the form of
  the 홈페이지 row: "릴리스 페이지" ("Releases page"; until #985 "릴리스 페이지
  열기", "Open the releases page", whose English was cut at the window's
  width; wording to be reviewed by the maintainer), the
  destination shown at its end (`github.com/ndotcom/garim/releases`), so
  the user sees where they are sent before leaving Garim; it hands the
  constant `https://github.com/ndotcom/garim/releases/latest` to the
  browser and nothing taken from the file (on Linux the address is plain
  text, as for the other rows). Whenever the 버전 screen is open the row
  shows this run's last check: nothing if none was made; checking, while
  one runs; up to date; a newer version with its date and the releases
  row; that it could not check; or that this Garim cannot read the
  release file, with the releases row. It is this RUN's: nothing is stored,
  and after a new start the row shows nothing until a check is made.
  Leaving the 버전 screen, a dialog over it, or hiding the window do not forget
  it (ADR-0029, section 8). For a screen reader, a result that is
  already there when the screen is opened is part of the page and is not
  announced; one that arrives while it is open is announced politely.
  No "last checked" time is kept or shown. While no update key is compiled in, none of this is drawn.
- **What the line shows of an install (ADR-0029, sections 7 and 8 and
  the amendment of 2026-12-15; entered by the coordinator on
  2026-12-16; every sentence below is a draft for the maintainer's
  wording pass, ids `about-install-*`).** The same ONE line, and one
  announcement, also carries an install's state. What it shows, the
  first rule that applies: (1) while a new version is being fetched or
  installed, that state's line, and a check that runs meanwhile does
  not replace it; (2) while a check runs, the checking line; (3) a
  standing install state's line; (4) otherwise the check's result as
  above. Under the line, on a row of its own at the trailing end, one
  button 지금 설치 ("Install now") for the three states that can be
  pressed (offered; ready; a download that failed in passing; a press
  on ready begins the install with the slice that installs, and before
  it does nothing); 지금
  확인 is disabled while a check runs and while a version is fetched or
  installed. With the pressed download (slice G9b2) the states offered,
  fetching, ready and not fetched are reachable, and all five "not
  possible here" reasons (three were reachable before it; it adds "not
  in Applications" and "the camera is off", and gives "cannot be
  changed" its second cause, a copy the user may not write); installing
  and not installed come with the slice that installs. With automatic update on a
  newer version is fetched without a press (slice G9e): after a failed
  automatic download the line is "새 버전을 받지 못했어요: <x.y.z>.
  나중에 가림이 다시 시도해요." with the button 지금 설치 beside it (a
  press fetches again and, at the screen, goes on to install); the next
  attempt by Garim itself is the next check that finds the version.
  "Offered" can still stand with the setting on (a check that ended
  while it was off; a lasting condition that withheld the download): it
  keeps the pressed line and its button.
  While the camera extension's state is unknown the line shows nothing
  of the install: no offer, no "ready" and no camera-off line, which is
  shown only while the extension is known to be off (ADR-0029's second
  amendment of 2026-12-17); the Version screen asks for a new read at
  once and then at most every 5 seconds, while the window is not hidden
  to the tray and the extension's answer decides what the screen shows
  (a file is ready, or no lasting reason stands, no download runs and
  nothing bars the offer for the run: a file refused in this run, a
  sweep at this start that did not end clean, a download that was
  stopped). A window that is minimised, covered or on another Space counts as
  not hidden: a stated cost. The lines,
  each
  ending in the version after a colon where the sentence would need a
  particle on it:
  - Not possible here, no button: "새 버전이 나왔어요: <x.y.z>. 이
    Mac에서는 가림이 설치할 수 없어요."; "… Garim Camera를 켜면 설치할
    수 있어요." (no install button without a switched-on camera
    extension, also for a press); "… 이 위치의 가림은 바꿀 수 없어요.";
    "… 이 가림은 새 버전을 설치할 수 없어요." (`about-install-not-this-copy`;
    it is also the line of a Garim that does not run from
    `/Applications/Garim.app`, whose own line (the next item) says what
    to do; on the screen that line stands above the status line).
  - A copy that cannot update itself (macOS; ADR-0012's amendment of
    2026-12-21): while the install place was read and is not
    `/Applications/Garim.app`, one line stands under the sentence about
    checking, whatever the strip's close (4.6) and whether or not a
    newer version was found: "이 가림은 스스로 업데이트할 수 없어요.
    가림을 종료하고, 내려받은 Garim 디스크 이미지를 열어 거기 있는 가림을
    응용 프로그램 폴더로 끌어 옮긴 뒤(이미 있으면 바꾸기) 거기서 다시
    여세요." / "This copy of Garim cannot update itself. Quit Garim,
    open the Garim disk image you downloaded, drag Garim from it into
    the Applications folder (replace the one there), then open it from
    there." It fits at the window's minimum height (32 pt to spare
    under the bare-face strip, measured in the pseudo locale). (Entered
    by the coordinator on 2026-12-21; drafts for the maintainer's
    wording review.)
  - Offered, with the button (automatic update off, the extension
    switched on): "새 버전이 나왔어요: <x.y.z>. 지금 설치를 누르면
    받아서 설치해요.".
  - Fetching: "새 버전을 받고 있어요: <x.y.z>".
  - Ready, always with the button 지금 설치 (the maintainer,
    2026-12-19: a user who wants the version now must have a way): with
    automatic update on the line is "새 버전을 받았어요: <x.y.z>. 가림
    창을 닫아 두고 카메라를 쓰는 앱이 없으면 가림이 설치를 시도해요.";
    with it off, "… 지금 설치를 누르면 설치해요."; after a press
    refused because an app is using the camera, or after an unattended
    install was postponed by a reader that is still counted when the
    window is opened, "… 카메라를 쓰는 앱이 있어서 지금은 설치할 수
    없어요.". Only the line differs by the switch; the button and the
    releases row are the same under both. A pressed download that ends goes on to install
    by itself, with no further press, only while the window is visible
    and focused on the Version screen at the download's end, with no
    wake since the press; otherwise, and when a condition of the
    install does not hold, the file rests at ready with its button
    (ADR-0029's third amendment of 2026-12-17, with its three stated
    limits). The "an app is using the camera" line is shown
    when an app is using the camera at a press or while the install is
    sealed; it stays through a reader count that is unknown for a
    moment and goes back to ready at the first known zero.
  - Installing: "설치하고 있어요: <x.y.z>", shown from the press (with
    the slice that installs). While a press is pending or the install
    is sealed the screen carries one more sentence (a draft string, on
    the maintainer's wording list): "이 화면을 벗어나면 설치를 멈춰요."
    ("Leaving this screen stops the installation."); it is not shown
    while a version is fetched, while Garim only clears up after a
    postponement, nor in any other state. Leaving the screen before the hand-over ends the install,
    and the screen later shows ready again or what the clearing-up
    reported.
  - Not installed: "설치하지 못했어요: <x.y.z>. 가림을 다시 시작하면
    가림이 다시 시도해요." (automatic), "… 가림을 다시 시작한 뒤에 다시
    설치할 수 있어요.", or, with the releases row, "… 릴리스 페이지에서
    받아 주세요.". "Again after a restart" has no releases row; "by
    hand" has it.
  - Not fetched: "새 버전을 받지 못했어요: <x.y.z>. 나중에 가림이 다시
    시도해요.", or, with the releases row, "… 릴리스 페이지에서 받아
    주세요."; after a failure in passing, with the button, "… 지금 설치를
    누르면 다시 받아요." (a draft string, on the maintainer's wording
    list).
  The release's date is left out of these lines. A pressed check that
  fails under a standing install state leaves that state's line (the
  failure is not shown beside it: one line cannot say both).
  Precedents (read by the UI lane for its design): the checking line
  and a result with no last-checked time: Sparkle, WinSparkle, KeePassXC
  and VS Code (they show the result only for the moment; Garim keeps it
  for the run, by ADR-0029's section 8); the disabled trigger while a check
  runs: VS Code (the other three show a Cancel button, which Garim does
  not have: the check has one 30-second budget). They differ on the
  last control (WinSparkle a button, KeePassXC an inline
  link, neither showing the address); Garim shows the address, as its
  other outside rows do. (Wording to be reviewed by the maintainer.)
- The note is the maker's own words: translators keep its plain,
  spoken tone and do not embellish it.
- On macOS and Windows the GitHub, 홈페이지 and 이메일 rows are links: the whole
  row, the address shown at its end followed by an external-link glyph;
  role link, the address as its description. A click, or Enter or Space
  on the focused row, hands the address to the system's browser or mail
  client (`https://github.com/ndotcom`, `https://netwalk.me`, `mailto:` the e-mail address; the closed list of `rust.md`, the GitHub address on the maintainer's "열리게" of 2026-12-14). Garim
  itself opens no connection (invariant 3, ADR-0010). Nothing is opened
  while a dialog is up. A failure is silent in the window (one line in
  the log). The address is not copyable.
- On Linux the three rows are plain text until ADR-0010's rule for child
  processes is met.
- 버전 is plain text on every system.
- The note is shown only here: not in first run, not in the main window.

## 8. Language and accessibility

- The UI follows the system language; locale negotiation picks the best
  match and falls back to English. No language question in first run.
  The negotiation is over the shipped languages in the order the system
  lists the user's languages: a region the shipped language does not
  name still matches it (a Latin-American Spanish system gets `es`), and
  a language shipped for one region only serves the others (`pt-PT` gets
  `pt-BR`), which is the pinned negotiation library's own result
  (#1052 and the slices after it). (Entered by the coordinator on
  2026-12-29; wording to be reviewed by the maintainer.)
- English and Korean are written by the maintainer. Every other
  language is a machine-made translation that no native speaker has
  read: each of its files says so in its first line; the README does
  not say it yet (its paragraph on languages is in the draft, #607)
  (the maintainer, 2026-12-28: more languages, made that way;
  the method and what it found: `docs/roadmap.md`, 2026-12-29). Such a
  language quotes a system's own label only where that label was read
  at the system's own strings in that language; elsewhere its sentence
  describes the place. Its words for covering, for finding a face and
  for the mask are held by per-language lists of forbidden word stems
  (never a word for hiding, anonymity, recognition or protective
  equipment). A language's window may be ahead of the macOS camera
  prompt and of the Windows Setup in that language: the prompt needs
  the bundle's localisation and Setup offers a language only where the
  pinned Inno Setup ships an official file for it (German, French,
  Spanish, Brazilian Portuguese, Polish, Turkish, Russian, Ukrainian
  and Japanese of the planned ones; Setup is English for the others).
- All strings live in Fluent files, `i18n/<locale>/*.ftl`, with `en` as
  source and fallback. No literal UI text or string concatenation in code.
  "Garim Camera" is not translated, and neither is the name the system
  shows for the application (the bundle's name, "Garim", in Finder, the
  Dock, the privacy lists and the login items; the maintainer,
  2026-12-08). The window's own texts use the localised name
  (`window-app-name`: "가림" in Korean).
- Built for many languages: Fluent plurals, layouts tolerant of 40% longer
  text, right-to-left kept possible, fonts loaded per script, a
  pseudo-locale in CI.
- Tray tooltip and accessible name equal the state sentence. On macOS
  the status item gets no separate accessibility label: the tooltip and
  the menu's first line carry the sentence, as tray-icon, Qt, Electron
  and Chromium do; a label would need AppKit calls in `unsafe` code
  (a recorded gap; maintainer, 2026-12-02). The preview
  has a text equivalent: the badge's text and, when a strip is shown,
  the strip's sentence (one fixed sentence would be false while
  preparing or while a bare face is shown; entered by the coordinator on
  2026-12-08 under the maintainer's delegation; wording to be reviewed
  by them).
- Polite announcements only. Every control has a name, a selected state and
  a visible focus ring (Help's question rows have a name and an
  expanded state in place of a selected one; the accessibility bridge
  carries "expanded" to Windows only, so on macOS and Linux, and not on
  Windows, a row also carries the same state as its toggled value,
  which Linux reads as the button's pressed state and macOS as the
  button's value: what VoiceOver says of a closed
  row, an open row and a toggle is listened to by a person at the
  rehearsal, in Korean and in English); segmented controls and swatches are single tab
  stops with arrow keys. Each control is one Tab stop and a radio group:
  Tab enters at the chosen item; the left and up arrows choose the
  previous item and the right and down arrows the next; the choice
  follows the arrow; the arrows stop at the first and last item and do
  not wrap; Space and Enter change nothing (the WAI-ARIA radio group
  pattern; WinUI's RadioButtons and GTK 4 do not wrap). The focus ring is
  drawn round the chosen item only while the control has keyboard focus
  that came from the keyboard; a click chooses an item without showing
  the ring, and does not take focus away from a control that had it.
  Each item has a name and a selected state; the control has the label
  as its name (the mask row's two groups each have their visible title
  as their name); no chosen item's name is shown at the right of a
  label row since 2026-12-14 (the mask's colour row and the emoji row
  showed one until then), and each item keeps its own name.
- Text follows display scaling and a high-contrast theme exists (not in
  0.1.0: 0.1.0 has neither). What 0.1.0 has: every control shows a
  visible focus ring, and the design tokens' contrast is checked by a
  test that comes with the accessibility slice of 0.1.0. (Entered by the coordinator on 2026-12-08 under the
  maintainer's delegation; wording to be reviewed by them.)

## 9. What other people see

| Situation | Picture |
| --- | --- |
| Start-up (also while Garim is being started by an app reading the camera), device change, error | Neutral frame, no text |
| Face found | Scene with the cover on every face that counts; a face whose record was made after a confirmed face had been detected since the start or a capture silence is bare until it is confirmed (at least 0.3 seconds and three detections, or confirmation inherited from a remembered place or from the region of a held confirmed face), a capture silence not changing this for a record made before it; alone it is a face not found (7.0) |
| Brief loss | Cover held and enlarged (for a face that counts) |
| Person present, face not found | Whole picture strongly blurred (default); a solid frame or a background image, with nothing from the camera; or as is |
| Nobody in the picture | The scene with the background effect |
| Garim not running and not being started, or not started within the start-up allowance | Icon and "가림이 실행 중이 아니에요", in the system's language [2026-12-27: no words: the app icon and a camera-off glyph on the neutral grey, one picture for every language (ADR-0012 rule 1's amendment of that day); on macOS the allowance is 10 seconds, counted from the latest of a host frame, a reader's stream start and a wake; shown by the macOS camera extension from its version 1.0.3; on Windows (2026-12-28, #163's Windows half) the camera filters show it too, 10 seconds after the latest sign that Garim may send soon, and at once when no Garim is there at a program's open; Linux still shows the neutral frame] |

## 10. Behaviour requirements raised by the reviews (need ADRs)

Items 1 to 5 and 8 are decided by ADR-0012, item 6 on 2026-12-08; item 7
is open.

1. Garim Camera stays enumerable when Garim is not running and across
   reboots; the driver emits the "not running" frame.
2. A consumer connecting starts the host where the OS allows it.
3. When the last consumer disconnects, the physical camera is released
   immediately; on macOS the monitor re-checks after release.
4. The normal-camera monitor watches every video device other than Garim
   Camera, including hot-plugged ones.
5. Wake from sleep sends the neutral frame until the first processed frame.
6. Windows: the installer registers Garim Camera (ADR-0009, ADR-0019,
   ADR-0021); there is no in-app install step and no second UAC prompt.
   (Decided by the coordinator on 2026-12-08 under the maintainer's
   delegation; wording to be reviewed by them.)
7. Linux: PipeWire works for Firefox only today; Zoom and Chrome need the
   v4l2loopback path, offered just in time.
8. Register start at login only after Garim Camera is installed.

## 11. Build order

1. Main window: top bar, preview with the state badge, three controls.
2. Setup line with just-in-time help; native tray menu; the normal-camera notice.
3. Settings; face-not-found setting; backgrounds.
4. i18n, accessibility pass, Help pages.
