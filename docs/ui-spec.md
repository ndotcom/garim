# Garim UI specification

Status: draft v2, revised after two independent red-team reviews
(`docs/ui-review/redteam-exposure.md`, `docs/ui-review/redteam-usability.md`).
Open owner decisions are marked **DECISION**. Items that change
`garim-core`/`garim-vcam` behaviour are collected in section 8 and need ADRs.

## 1. Who uses it and when

- A student five minutes before an online lecture, or an employee joining a
  group call, who does not want their face shown. Not technical, often
  anxious: one exposed frame in a recorded meeting is permanent.
- Daily use needs zero interaction: Garim wakes when a meeting app reads
  "Garim Camera" and rests when it stops.
- Interaction happens at first run, in a quick check before a call, in a
  mid-call adjustment, and when something is wrong two minutes before class.

## 2. The boundary of the promise

Garim guarantees that **no uncovered frame leaves through Garim Camera**. It
cannot guarantee what a meeting app sends when that app reads a different
camera. The dominant real-world failure is exactly that: the meeting app is
not on Garim Camera. Therefore:

- The UI never says "this is what others see" without evidence that an app
  is reading Garim Camera.
- "Another app is reading a physical camera" is a first-class state
  (**Face visible**) with its own alert channel, not a notification among
  others.
- No Garim surface ever renders an uncovered frame, including camera-picker
  thumbnails and the first-run preview before models are loaded.

## 3. Goals (testable)

| ID | Goal | Measure |
| --- | --- | --- |
| G1 | Know whether my face is covered in the app that is sending | State sentence available from tray tooltip, menu and main window; five glyphs distinguishable at 16 px in one colour |
| G2 | Zero steps in daily use | No window opens during a normal call, except the Face-visible alert |
| G3 | First run succeeds | Windows (admin): 3 min. macOS: 5 min. Linux PipeWire: 2 min. Linux v4l2loopback: not timed, may need a reboot |
| G4 | The wrong-camera mistake is caught | Windows: alert within 2 s with the app name. macOS/Linux: after debounce, within 5 s, app name only when attributable |
| G5 | Mid-call change is quick | Two clicks with a windowed meeting app; one hotkey for "hide whole picture" in full screen |
| G6 | No ambiguous state | Every state has a distinct silhouette, a text sentence and a reason line |

## 4. States

Five tray glyphs, readable as monochrome silhouettes. Precedence, highest
first: Face visible > Setup needed > Whole picture hidden > Face covered >
Resting.

| Glyph | Label (ko / en) | When | Secondary text |
| --- | --- | --- | --- |
| Triangle with "!" | 얼굴 노출 경고 / Face visible | Another app is reading any video device other than Garim Camera | "Zoom이 일반 카메라를 사용 중입니다" or, when the app is unknown, "다른 앱이 일반 카메라를 사용 중입니다" |
| Mask with dot | 설정 필요 / Setup needed | Camera permission or virtual camera missing, not approved, or removed | First failing check + "고치기" |
| Solid rectangle | 화면 전체 가리는 중 / Whole picture hidden | Manual, face not found, camera cannot open, pipeline error | Reason: "직접 켬" / "얼굴을 찾는 중" / "카메라를 열 수 없음" |
| Solid mask | 얼굴 가리는 중 / Face covered | Every tracked face is covered | "준비 중 · 얼굴은 보이지 않습니다" while warming; "넓게 가리는 중" while holding; face count when more than one |
| Hollow mask | 쉬는 중 · 카메라 꺼짐 / Resting, camera off | No app is reading Garim Camera | "어떤 앱도 Garim Camera를 쓰고 있지 않습니다" |

Rules:

- Face visible is the only use of the danger colour.
- Unfinished optional setup steps never raise a tray state.
- "Face covered" means every tracked face. If a track expires while a
  person is still segmented in its last region, the state is Whole picture
  hidden.
- After the user follows "Show my real face…", the status reads
  "지금은 일반 카메라입니다 (얼굴 보임)" with the hollow glyph, and the alert
  is suppressed for that session only.
- There is no Pause and no Off. The single manual control is
  **화면 전체 가리기 / Hide whole picture**.
- The device name is the literal string "Garim Camera" in every locale,
  because that is what meeting apps list.

## 5. Surfaces

### 5.1 Entry points

- Launching Garim while it runs opens the main window. The main window
  offers every command; nothing is tray-only.
- Tray: the native menu is the baseline on all three OSes. A popover with a
  small preview is an enhancement on Windows and macOS only, after a
  prototype. The popover never starts the camera.
- Linux without a StatusNotifier host: one-time note that the app list
  opens Garim.

Native menu, top to bottom: state sentence (disabled item), 화면 전체
가리기 (check item, shows the hotkey), 가리는 방식 (submenu), 내 얼굴 그대로
보이기…, 가림 열기, 문제 해결, 도움말, 한국어 / English, 가림 종료.

### 5.2 Face-visible alert (Garim-drawn, not an OS notification)

- A small always-on-top window on every display, with a sound, shown when
  the Face visible state begins. An OS notification is sent as well.
- Primary action: **지금 회의 앱에서 비디오를 끄세요** with the per-app
  shortcut when the app is known. Secondary: "Garim Camera로 바꾸는 방법".
  Tertiary: "의도한 것입니다" (this session) and "이 앱은 알리지 않기"
  (per app, reversible in Settings). No global off switch.
- Stays until the condition clears or the user answers.
- Debounced against short opens; ignores Garim's own sessions and infrared
  cameras.
- The monitor observes device state only. It never opens another device to
  look.

### 5.3 First run (resumable)

0. **Preflight** (no screen unless it fails): macOS app is in /Applications;
   Windows token can elevate; Linux has PipeWire. A failure shows one
   sentence and one action. Windows without admin gets "관리자에게 보낼
   안내문 복사" and no tray badge.
1. **Promise and preview of prompts**: on-device, no account; "시스템이
   3번 물어봅니다: 카메라, Garim Camera 설치, 알림"; exam-software warning;
   language switch.
2. **Camera**: permission, pick camera, covered preview with the banner
   "아직 보호되지 않습니다. 회의 앱은 아직 일반 카메라를 사용합니다".
   Includes "손으로 카메라를 가려 보세요" to show Whole picture hidden live,
   and one screen "여전히 보이는 것" (hair, clothes, room, voice, display
   name; eyes and forehead for the mask mode).
3. **Install Garim Camera** (required; "나중에 하기", not "skip"):
   - macOS: open the exact pane; text path per OS version; 30 s timeout
     state with "다시 요청"; says the Mac password is needed.
   - Windows: explains the UAC prompt first.
   - Linux: PipeWire path needs nothing. v4l2loopback is "advanced", with
     four detected states and the persistent configuration, never a one-off
     command.
4. **Self-test and alerts**: Garim reads its own virtual camera and shows
   "Garim Camera 작동 확인됨". Requests notification permission with the
   reason, and plays a test alert the user confirms.
5. **Select it in your meeting app** (optional): "회의 앱을 완전히 종료한 뒤
   다시 여세요"; per-app no-meeting preview location; 60 s timeout help;
   "다른 카메라를 선택하면 가림이 전혀 적용되지 않습니다"; "급할 때는 회의
   앱의 비디오 중지가 가장 빠릅니다". Complete only after a stream
   sustained for 3 s.
6. **Done**: start at login (on; registered already at step 2), update
   check (off), hotkey for Hide whole picture (on, conflict-checked),
   "아이콘을 항상 보이게 하기".

Only steps 0, 2 and 3 are required; only they raise Setup needed.

### 5.4 Main window

- State banner: glyph, state sentence, reason line, and the buttons
  화면 전체 가리기 and 문제 해결.
- Preview with an evidence-based caption:
  - consumer connected: "Zoom에 이렇게 보내는 중";
  - none: "Garim Camera를 선택한 앱에만 이렇게 보입니다. 지금은 어떤 앱도
    쓰고 있지 않습니다";
  - Face visible: the preview is replaced by the alert content.
  Mirror toggle changes the caption ("거울 보기 · 상대방에게는 좌우가
  반대로 보입니다").
- A text status line for screen readers and quick reading:
  "얼굴: 마스크(흰색) · 배경: 흐림 · 사용 앱: Zoom".
- Look panel: 가리는 방식 (each option states what it covers), colour with
  its name and a check mark, 가리는 범위 (딱 맞게 / 넉넉하게 / 아주
  넉넉하게), background, camera.
- Apps list: every app seen on Garim Camera or a physical camera, with
  "Garim Camera 확인됨 (날짜)" or "마지막에 일반 카메라 사용", and "이 앱
  확인하기".
- The preview starts automatically only when the user opened the window,
  and says "미리보기 중 — 카메라가 켜져 있습니다". Windows opened by the app
  show "미리보기 켜기".
- Minimum 720×480 logical px; below 900 px wide the Look panel moves under
  the preview.

### 5.5 Cover modes

| Mode | Covers | Still visible |
| --- | --- | --- |
| 마스크 (3D, six colours) | Nose, mouth, chin, cheeks | Eyes, brows, forehead, hair |
| 얼굴 전체 | Whole face oval plus margin, solid or blurred | Hair outline |
| 모자이크 | Whole face oval, cell size with a floor relative to face width | Hair outline |
| 이모지 | Whole face oval plus margin | Hair outline |

**DECISION**: default mode. The mask is the product's signature but leaves
the upper face visible; people who know the user may recognise them.
Recommended: default "얼굴 전체", with the mask one click away and labelled
honestly.

Strength floors (not user-adjustable below): blur radius and mosaic cell as
a fraction of face width; emoji and full-face extent at least the face oval
plus margin; margin never zero. Battery saver raises the margin and says so.

### 5.6 Settings

- **가림**: 가리는 범위 (one control, also in the Look panel); "얼굴을
  놓쳤을 때 화면 전체를 가리기까지: 바로 / 보통 / 천천히" with the helper
  "어느 쪽이든 얼굴은 보이지 않습니다"; what Whole picture hidden looks
  like.
- **배경**: default mode, library, import.
- **성능**: 자동(권장) / 배터리 절약 — 움직임이 덜 부드러움 / 고화질 —
  배터리·팬 소음 증가.
- **단축키**: one default (Hide whole picture). Hotkeys only move toward
  more cover; returning needs the menu or a 1 s hold with on-screen
  confirmation.
- **알림**: per-app "do not alert" list.
- **일반**: language (live), start at login, update check, text size,
  high-contrast theme.
- **Garim Camera**: status, 고치기, "Garim Camera 제거 (드라이버만)".
  Repair, removal and update are disabled while any app is connected or any
  camera is in use, with the reason shown.
- **가림 완전히 제거…**: checklist (driver, login item, settings and
  images), ending with "제거 후에는 회의 앱이 일반 카메라를 사용합니다.
  다음 회의부터 얼굴이 그대로 보입니다."
- **정보**: version, licences, diagnostics (per-stage ms, device, GPU
  toggle, resolution), "진단 로그 보기" which shows the redacted text before
  copying.

All faces are always covered; there is no "cover other faces" toggle.

### 5.7 Two exits that must always be reachable

- **내 얼굴 그대로 보이기…**: a three-line guide with the literal device
  names ("회의 앱 카메라 목록에서 'FaceTime HD Camera'를 고르세요. 다시
  가리려면 'Garim Camera'를 고르세요."), releases the physical camera
  immediately, suppresses the alert for this session.
- **문제 해결**: runs checks in order (Garim Camera present, camera
  permission, physical camera opens, an app is connected, another app on a
  physical camera) and shows only the first failure with one action. Offers
  "새 버전 확인 (이번 한 번만 인터넷 사용)".

### 5.8 Notifications and messages

| Event | Channel | Text (ko) | Action |
| --- | --- | --- | --- |
| Face visible | Alert window + sound + OS notification + tray | see 5.2 | 비디오 끄기 안내 |
| Whole picture hidden for 5 s (face not found) | In-app toast, polite announcement once | "얼굴을 찾지 못해 화면 전체를 가리는 중입니다. 카메라를 바꾸지 마세요." | 조명·거리 도움말 |
| Camera cannot open | Banner | "카메라를 열 수 없습니다 — 다른 앱이 사용 중이거나 연결이 끊겼습니다" | 카메라 선택 |
| Camera image is black | Banner | "카메라 화면이 검게 나옵니다 — 덮개나 카메라 끄기 키를 확인하세요" | — |
| Garim Camera missing at login or wake | Setup needed + alert if a camera is in use | "Garim Camera가 없습니다. 회의 앱이 일반 카메라로 얼굴을 그대로 보낼 수 있습니다." | 고치기 |
| Quality reduced | Status line | "성능에 맞춰 단순한 방식으로 전환했습니다" | — |
| Update available | Settings badge only; hidden while an app is connected | "업데이트 (약 1분, 회의 앱을 다시 시작해야 할 수 있음)" | 나중에 |

Quit shows "종료하면 잘못된 카메라 경고가 꺼지고 회의 앱에는 빈 화면이
나갑니다" and is refused while an app is connected.

### 5.9 Substitute frames (what other people see)

- **Starting**: neutral frame, no text.
- **Whole picture hidden**: solid neutral frame by default; when caused by
  an error it is always solid. Optional variant: the scene downscaled to a
  fixed tiny size and upscaled, independent of face size. **DECISION**
  (recommended: solid default).
- **Garim not running** (drawn by the driver after ~3 s without the host):
  icon and one line, "가림이 실행 중이 아닙니다".
- No logo otherwise.

## 6. Accessibility and text

- Tray tooltip and accessible name always equal the state sentence; a menu
  command reads the status.
- Assertive announcement only for Face visible.
- Chips and swatches are single tab stops with arrow keys, named, with
  selected state; focus ring at least 2 px at 3:1.
- Every guide picture has the full text path.
- Text follows display scaling and an in-app size setting; high-contrast
  theme; CJK fallback font so device and app names never render as boxes.
- Screen-reader smoke test (NVDA, VoiceOver, Orca) of first run belongs to
  build step 2.

## 7. Build order

1. Main window preview, mode switch, state banner.
2. Native tray menu, first run with failure branches, Face-visible alert,
   troubleshooting, screen-reader smoke test.
3. Colours, backgrounds, substitute frames, apps list.
4. Settings completeness, hotkey, i18n, popover prototype.

## 8. Behaviour requirements raised by the review (need ADRs)

1. Garim Camera stays enumerable when Garim is not running and across
   reboots; the driver emits the "not running" frame.
2. A consumer connecting starts the host where the OS allows it; a login
   agent restarts it after a crash and reports whether cover was kept.
3. When the last consumer disconnects, the physical camera is released
   immediately (cooldown keeps models warm, not the device) and the monitor
   re-checks; on macOS the same release-and-recheck runs on device or
   consumer changes.
4. The wrong-camera monitor watches every video device other than Garim
   Camera, including hot-plugged ones.
5. Wake from sleep and session switch enter the starting frame until the
   first covered frame.
6. Per-face fail-closed: an expired track with a person still present forces
   Whole picture hidden; detections are never filtered out for covering.
7. One identically named device per meeting-app view on Windows.
