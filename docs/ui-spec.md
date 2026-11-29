# Garim UI specification

Status: draft v3. v2 followed two red-team reviews (`docs/ui-review/`); v3
applies ADR-0004: Garim is an appearance tool, not an anonymity tool, and
what happens when the face cannot be found is a user setting. Items that
change `garim-core`/`garim-vcam` behaviour are in section 8 and need ADRs.

## 1. Who uses it and when

- A student before an online lecture or an employee joining a group call
  who does not want to show their bare face and wants to look presentable.
  Not technical. They are not hiding who they are.
- Daily use needs zero interaction: Garim wakes when a meeting app reads
  "Garim Camera" and rests when it stops.
- Interaction happens at first run, in a quick check before a call, in a
  mid-call adjustment, and when something is wrong two minutes before class.

## 2. What Garim does and does not cover

Garim covers faces in the picture that goes out through Garim Camera. It has
no effect when a meeting app reads a different camera, and that is the most
common real-world slip. Therefore:

- The UI says "sending this to Zoom" only with evidence that the app is
  reading Garim Camera.
- "A meeting app is using the normal camera" is its own state with a quiet
  Garim-drawn notice, because OS notifications are hidden during full-screen
  meetings and screen sharing.
- UI copy says "cover" (가리다). It never claims anonymity.

## 3. Goals (testable)

| ID | Goal | Measure |
| --- | --- | --- |
| G1 | Know whether my cover is on in the app that is sending | State sentence in tray tooltip, menu and main window; four glyphs distinguishable at 16 px in one colour |
| G2 | Zero steps in daily use | No window opens during a normal call, except the normal-camera notice |
| G3 | First run succeeds | Windows (admin): 3 min. macOS: 5 min. Linux PipeWire: 2 min. Linux v4l2loopback: not timed |
| G4 | The wrong-camera slip is noticed | Windows: notice within 2 s with the app name. macOS/Linux: after debounce, within 5 s |
| G5 | Mid-call change is quick | Two clicks from the tray menu |
| G6 | No ambiguous state | Every state has a distinct silhouette, a sentence and a reason line |

## 4. States

Four tray glyphs, readable as monochrome silhouettes. Precedence, highest
first: Normal camera in use > Setup needed > Face covered > Resting.

| Glyph | Label (ko / en) | When | Secondary text |
| --- | --- | --- | --- |
| Camera | 일반 카메라 사용 중 / Normal camera in use | A meeting app is reading a video device other than Garim Camera | "Zoom이 일반 카메라를 사용 중입니다. 마스크 없이 나가고 있습니다." |
| Mask with dot | 설정 필요 / Setup needed | Camera permission or Garim Camera missing, not approved, or removed | First failing check + "고치기" |
| Solid mask | 얼굴 가리는 중 / Face covered | An app reads Garim Camera | see below |
| Hollow mask | 쉬는 중 · 카메라 꺼짐 / Resting, camera off | No app is reading Garim Camera | "어떤 앱도 Garim Camera를 쓰고 있지 않습니다" |

Secondary text under "Face covered", following the cover policy (ADR-0004):

| Pipeline state | Text |
| --- | --- |
| Start-up | 준비 중 |
| Covered | 마스크(흰색) · 배경 흐림 |
| Holding (brief loss) | 얼굴을 놓쳐 넓게 가리는 중 |
| Person present, face not found | 얼굴을 찾는 중 · 흐리게 처리 중 / 단색 화면 / 그대로 내보내는 중 (per setting) |
| Nobody in the picture | 화면에 사람이 없습니다 |

Rules:

- There is no Pause, no Off and no manual whole-picture cover. To stop
  video the user uses the meeting app's own button; to show a bare face
  they select the normal camera in the meeting app.
- Unfinished optional setup steps never raise a tray state.
- All detected faces are covered; there is no "only my face" mode.
- The device name is the literal string "Garim Camera" in every locale.

## 5. Surfaces

### 5.1 Entry points

- Launching Garim while it runs opens the main window. The main window
  offers every command; nothing is tray-only.
- Tray: the native menu is the baseline on all three OSes. A popover with a
  small preview is an enhancement on Windows and macOS only, after a
  prototype. The popover never starts the camera.
- Linux without a StatusNotifier host: one-time note that the app list
  opens Garim.

Native menu, top to bottom: state sentence (disabled item), 가리는 방식
(submenu), 내 얼굴 그대로 보이기…, 가림 열기, 문제 해결, 도움말, 설정,
가림 종료.

### 5.2 Normal-camera notice (Garim-drawn, quiet)

- A small always-on-top card in a screen corner, no sound, neutral colours,
  shown when a meeting app starts using a video device other than Garim
  Camera. An OS notification is sent as well.
- Text: "Zoom이 일반 카메라를 사용 중입니다. 마스크 없이 나가고 있습니다."
  When the app is unknown: "다른 앱이 일반 카메라를 사용 중입니다."
- Actions: "Garim Camera로 바꾸는 방법", "괜찮습니다" (this session),
  "이 앱은 알리지 않기" (per app, reversible in Settings).
- Stays until the condition clears or the user answers. Debounced against
  short opens; ignores Garim's own sessions and infrared cameras.
- The monitor observes device state only. It never opens another device.

### 5.3 First run (resumable)

0. **Preflight** (no screen unless it fails): macOS app is in /Applications;
   Windows token can elevate; Linux has PipeWire. A failure shows one
   sentence and one action. Windows without admin gets "관리자에게 보낼
   안내문 복사" and no tray badge.
1. **Welcome**: on-device, no account; "시스템이 3번 물어봅니다: 카메라,
   Garim Camera 설치, 알림"; exam-software warning.
2. **Camera**: permission, pick camera, covered preview with the banner
   "아직 회의 앱에 적용되지 않았습니다".
3. **Install Garim Camera** (required; "나중에 하기", not "skip"):
   - macOS: open the exact pane; text path per OS version; 30 s timeout
     state with "다시 요청"; says the Mac password is needed.
   - Windows: explains the UAC prompt first.
   - Linux: PipeWire path needs nothing. v4l2loopback is "advanced", with
     four detected states and the persistent configuration.
4. **Self-test and notice**: Garim reads its own virtual camera and shows
   "Garim Camera 작동 확인됨". Requests notification permission with the
   reason.
5. **Select it in your meeting app** (optional): "회의 앱을 완전히 종료한 뒤
   다시 여세요"; per-app no-meeting preview location; 60 s timeout help;
   "다른 카메라를 선택하면 가림이 적용되지 않습니다". Complete only after a
   stream sustained for 3 s.
6. **Done**: start at login (on; registered at step 2), update check (off),
   "아이콘을 항상 보이게 하기".

Only steps 0, 2 and 3 are required; only they raise Setup needed.

### 5.4 Main window

- State banner: glyph, state sentence, secondary text, 문제 해결.
- Preview with an evidence-based caption:
  - consumer connected: "Zoom에 이렇게 보내는 중";
  - none: "Garim Camera를 선택한 앱에만 이렇게 보입니다. 지금은 어떤 앱도
    쓰고 있지 않습니다".
  Mirror toggle changes the caption.
- Look panel: 가리는 방식, colour with its name and a check mark,
  가리는 범위 (딱 맞게 / 넉넉하게 / 아주 넉넉하게), background, camera.
- Apps list: every app seen on Garim Camera or a normal camera, with
  "Garim Camera 확인됨 (날짜)" or "마지막에 일반 카메라 사용", and "이 앱
  확인하기".
- The preview starts automatically only when the user opened the window,
  and says "미리보기 중 — 카메라가 켜져 있습니다". Windows opened by the app
  show "미리보기 켜기". The preview always shows the processed output.
- Minimum 720×480 logical px; below 900 px wide the Look panel moves under
  the preview.

### 5.5 Cover modes

Default: 마스크 (3D, six colours). Others: 얼굴 전체 (solid or blurred face
oval), 모자이크, 이모지. Blur radius and mosaic cell have a floor relative to
face width so the cover never becomes cosmetic-only; the margin is never
zero.

### 5.6 Settings

- **가림**:
  - 가리는 범위 (one control, also in the Look panel).
  - **사람은 있는데 얼굴을 못 찾을 때**: 강하게 흐리기 (기본) / 화면 전체
    단색 / 그대로 보여주기. Helper: "고개를 돌리는 정도의 짧은 순간에는
    마스크를 그대로 유지합니다. 이 설정은 그 뒤에도 얼굴을 못 찾을 때
    적용됩니다." Choosing "그대로 보여주기" shows "얼굴이 그대로 보일 수
    있습니다".
  - The grace period is fixed; it is not a setting.
- **배경**: default mode, library, import.
- **성능**: 자동(권장) / 배터리 절약 — 움직임이 덜 부드러움 / 고화질 —
  배터리·팬 소음 증가.
- **알림**: per-app "do not notify" list.
- **일반**: language ("시스템 언어 따르기" by default, or a specific
  language; applies live), start at login, update check, text size,
  high-contrast theme.
- **Garim Camera**: status, 고치기, "Garim Camera 제거 (드라이버만)".
  Repair, removal and update are disabled while any app is connected, with
  the reason shown.
- **가림 완전히 제거…**: checklist (driver, login item, settings and
  images), ending with "제거 후에는 회의 앱이 일반 카메라를 사용합니다."
- **정보**: version, licences, diagnostics, "진단 로그 보기" which shows the
  redacted text before copying.

### 5.7 Two exits that must always be reachable

- **내 얼굴 그대로 보이기…**: a three-line guide with the literal device
  names, releases the physical camera immediately, suppresses the notice
  for this session.
- **문제 해결**: runs checks in order (Garim Camera present, camera
  permission, physical camera opens, an app is connected, another app on a
  normal camera) and shows only the first failure with one action. Offers
  "새 버전 확인 (이번 한 번만 인터넷 사용)".

### 5.8 Messages

| Event | Channel | Text (ko) | Action |
| --- | --- | --- | --- |
| Normal camera in use | Notice card + OS notification + tray | see 5.2 | 바꾸는 방법 |
| Face not found for a while | Status line only | "얼굴을 찾는 중 · 흐리게 처리 중" | 조명·거리 도움말 |
| Camera cannot open | Banner | "카메라를 열 수 없습니다 — 다른 앱이 사용 중이거나 연결이 끊겼습니다" | 카메라 선택 |
| Camera image is black | Banner | "카메라 화면이 검게 나옵니다 — 덮개나 카메라 끄기 키를 확인하세요" | — |
| Garim Camera missing at login or wake | Setup needed | "Garim Camera가 없습니다. 회의 앱이 일반 카메라를 사용하게 됩니다." | 고치기 |
| Quality reduced | Status line | "성능에 맞춰 단순한 방식으로 전환했습니다" | — |
| Update available | Settings badge only; hidden while an app is connected | "업데이트 (약 1분, 회의 앱을 다시 시작해야 할 수 있음)" | 나중에 |

Quit shows "종료하면 회의 앱에는 '가림이 실행 중이 아닙니다' 화면이
나갑니다" and is refused while an app is connected.

### 5.9 What other people see

| Situation | Picture |
| --- | --- |
| Start-up, device change, error | Neutral frame, no text (drawn by the driver until the host is ready) |
| Face found | Scene with the cover on every face |
| Brief loss | Cover held and enlarged |
| Person present, face not found | Whole picture strongly blurred (default), solid frame, or the picture as is |
| Nobody in the picture | The scene with the background effect |
| Garim not running (~3 s without the host) | Icon and one line, "가림이 실행 중이 아닙니다" |

No logo.

## 6. Language

- The UI follows the system language. Locale negotiation picks the best
  available match (for example `ko-KR` -> `ko`); when nothing matches, the
  UI is English. There is no language question during first run.
- Settings > 일반 > 언어 offers "시스템 언어 따르기" (default) and every
  shipped language by its own name (한국어, English, 日本語, …).
- All user-visible strings live in Fluent files, `i18n/<locale>/*.ftl`;
  English (`en`) is the source and the fallback for any missing message.
  Code never contains literal UI text.
- The device name "Garim Camera" and meeting-app names are not translated.
- Built for many languages from the start: plural and gender rules through
  Fluent, no string concatenation, layouts that tolerate 40% longer text,
  right-to-left mirroring kept possible, dates and numbers through the
  locale, fonts loaded per script (Latin and Korean bundled; other scripts
  fall back to system fonts), and a pseudo-locale in CI to catch hard-coded
  or clipped text.
- Wireframes are drawn in Korean as one example locale.

## 6.1 Accessibility and text

- Tray tooltip and accessible name always equal the state sentence; a menu
  command reads the status.
- Polite announcements only; nothing in this product is an alarm.
- Chips and swatches are single tab stops with arrow keys, named, with
  selected state; focus ring at least 2 px at 3:1.
- Every guide picture has the full text path.
- Text follows display scaling and an in-app size setting; high-contrast
  theme; CJK fallback font so device and app names never render as boxes.
- Screen-reader smoke test (NVDA, VoiceOver, Orca) of first run belongs to
  build step 2.

## 7. Build order

1. Main window preview, mode switch, state banner.
2. Native tray menu, first run with failure branches, normal-camera notice,
   troubleshooting, screen-reader smoke test.
3. Colours, backgrounds, face-not-found setting, apps list.
4. Settings completeness, i18n, popover prototype.

## 8. Behaviour requirements raised by the review (need ADRs)

1. Garim Camera stays enumerable when Garim is not running and across
   reboots; the driver emits the "not running" frame.
2. A consumer connecting starts the host where the OS allows it; a login
   agent restarts it after a crash.
3. When the last consumer disconnects, the physical camera is released
   immediately (cooldown keeps models warm, not the device) and the monitor
   re-checks; on macOS the same release-and-recheck runs on device or
   consumer changes.
4. The normal-camera monitor watches every video device other than Garim
   Camera, including hot-plugged ones.
5. Wake from sleep and session switch send the neutral frame until the
   first processed frame.
6. Cover policy as in ADR-0004; detections are never filtered out for
   covering.
7. One identically named device per meeting-app view on Windows.
