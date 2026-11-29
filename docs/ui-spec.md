# Garim UI specification

Status: draft v4 (simplified). History: v2 followed two red-team reviews,
v3 applied ADR-0004, v4 collapses the UI to one window after the onboarding
review (`docs/ui-review/redteam-onboarding.md`) and the owner's request for
a simpler product. The visual system is "Pogeun" (`docs/design/README.md`,
tokens in `design/tokens.json`). Items that change
`garim-core`/`garim-vcam` behaviour are in section 10 and need ADRs.

## 1. Principles

- Garim is an appearance tool: people use it so they do not have to show
  their bare face. It is not an anonymity or security tool (ADR-0004).
- Daily use needs zero interaction: Garim wakes when a meeting app reads
  "Garim Camera" and rests when it stops.
- One window, three controls. Anything a user does not need every week
  lives in Settings or Help, or is not shown at all.
- One sentence and one action at a time. Help for a failure appears only
  when that failure happens.
- UI copy says "cover" (가리다). It never claims anonymity.

## 2. Surfaces (complete list)

1. **Main window**: state line, preview, three controls.
2. **Tray icon and native menu**.
3. **Notice card**: a meeting app is using the normal camera.
4. **Settings**: one screen.
5. **Help**: bundled pages, opened from the main window or the tray menu.

There is no wizard, no popover, no separate dialogs, no apps list and no
status dashboard.

## 3. States

Four tray glyphs, readable as monochrome silhouettes at 16 px. Precedence,
highest first: Normal camera in use > Setup needed > Face covered > Resting.

| Glyph | Label (ko / en) | When |
| --- | --- | --- |
| Camera | 일반 카메라 사용 중 / Normal camera in use | A meeting app reads a video device other than Garim Camera |
| Mask with dot | 설정 필요 / Setup needed | Camera permission or Garim Camera missing |
| Solid mask | 얼굴 가리는 중 / Face covered | An app reads Garim Camera |
| Hollow mask | 쉬는 중 / Resting | No app reads Garim Camera; camera off |

The state line in the main window shows the same sentence, with the app
name when known ("얼굴 가리는 중 · Zoom"). A second, smaller line appears
only when it adds something: "얼굴을 찾는 중 · 흐리게 처리 중", "준비 중",
"카메라를 열 수 없습니다".

There is no Pause, no Off and no manual whole-picture cover. To stop video
the user uses the meeting app; to show a bare face they select the normal
camera in the meeting app (explained in Help).

## 4. Main window

- **State line** (top): glyph, sentence, and two icon buttons: Settings,
  Help.
- **Preview**: always the processed output. When no app is connected it
  starts only if the user opened the window, and the camera light is on
  while it runs.
- **Three controls** beside the preview:
  - 가리는 방식: 마스크 / 얼굴 전체 / 모자이크 / 이모지
  - 색: six mask-shaped swatches, with the selected colour's name
  - 배경: 그대로 / 흐림 / 이미지
- Launching Garim while it runs opens this window.
- Minimum size 720×340 logical px; below 700 px wide the controls move
  under the preview.

### 4.1 First run: three focused screens in the same window

Until setup is done the main window shows a setup view instead of the
controls: a picture on the left (a drawn masked figure, then the live
covered preview) and, on the right, the pleat stepper, one headline, one
sentence and one button. It is not a separate wizard: the view is computed
from facts at every launch (permission, driver, first connection), so there
is nothing to resume, and the same view is the repair screen when
permission or the driver goes missing later.

The pleat stepper is a small mask whose three pleats fill in as the three
steps complete (`components/SetupSteps` in the design system). No step
numbers are shown; screen readers get "3단계 중 1단계 완료".

| Step | Sentence (ko / en) | Action |
| --- | --- | --- |
| 1 | "마스크를 씌운 화면을 회의 앱으로 보냅니다. 모든 처리는 이 컴퓨터 안에서 합니다." / "Meeting apps see you with a mask on. Everything is processed on this computer." | 카메라 켜기 / Turn on camera |
| 2 (macOS) | "시스템 설정에서 Garim Camera 스위치를 켜면 설치됩니다. macOS가 '차단됨'이라고 알려도 정상입니다." / "Turn on the Garim Camera switch in System Settings to install it. macOS may say it was blocked; that is expected." After the click: the version-specific path and "기다리는 중…" | 시스템 설정 열기 / Open System Settings |
| 2 (Windows) | "Garim Camera를 설치합니다. Windows가 허용할지 물으면 '예'를 누르세요." / "Install Garim Camera. When Windows asks for permission, choose Yes." | 설치 / Install |
| 3 | "회의 앱의 카메라 목록에서 Garim Camera를 고르세요." / "Choose Garim Camera in your meeting app's camera list." Live line: "아직 Garim Camera를 쓰는 앱이 없습니다" | link: 어디서 고르나요? / Where is the camera list? |

- Step 2 is absent on Linux with PipeWire, and on Windows when the
  installer already registered the driver.
- Step 3 completes by detection: "Zoom이 Garim Camera를 사용 중입니다.
  설정이 끝났습니다." Then the window switches to the normal view. Step 3
  also offers "나중에 하기", which goes to the normal view; setup is still
  finished by the first detection.
- On install success, silently: self-test, register start at login, bring
  Garim to the front.
- The macOS camera purpose string carries the on-device promise: "얼굴
  위치를 찾아 마스크를 씌우는 데 카메라를 사용합니다. 영상은 이 Mac 밖으로
  나가지 않습니다."
- Not in first run: welcome screen, step counter, preferences, notification
  permission, camera picker, per-app tabs, exam-software note (Help).

### 4.2 Just-in-time help (in the setup view or under the state line)

| Situation | Text (ko) | Action |
| --- | --- | --- |
| macOS: back in Garim, switch still off | "Garim Camera가 아직 켜지지 않았습니다. {경로}에서 스위치를 켜 주세요." | 시스템 설정 다시 열기 |
| Windows: UAC cancelled | "설치가 취소되었습니다. Windows가 물을 때 '예'를 눌러야 설치됩니다." | 다시 설치 |
| No admin rights / managed device | "이 컴퓨터에서는 관리자만 설치할 수 있습니다." | 관리자에게 보낼 안내문 복사 |
| 30 s after install, nothing connected | "목록에 Garim Camera가 없으면 회의 앱을 완전히 종료한 뒤 다시 여세요." | 앱별 위치 보기 |
| Camera permission off | "카메라 권한이 꺼져 있습니다. 설정에서 가림의 카메라 사용을 켜 주세요." | 카메라 설정 열기 |
| Camera busy or unplugged | "카메라를 열 수 없습니다. 다른 앱이 사용 중이거나 연결이 끊겼습니다." | 카메라 선택 |
| No face for 3 s in preview | "얼굴을 찾는 중입니다. 화면을 정면으로 보고 얼굴 쪽을 밝게 해 주세요." | — |
| Linux, Zoom/Chrome | "Zoom과 Chrome은 추가 설치가 있어야 Garim Camera가 보입니다. Firefox에서는 지금 바로 됩니다." | 추가 설치 안내 |
| First window close after setup (once) | "가림은 트레이에서 대기하다가 회의 앱이 Garim Camera를 쓰면 켜집니다." | — |

## 5. Tray menu (native, all platforms)

State sentence (disabled item) · 가리는 방식 ▸ · 가림 열기 · 설정 · 도움말 ·
가림 종료.

On Linux without a tray host, a one-time note says the app list opens
Garim. Quit is refused while an app is connected, with the reason.

## 6. Notice card

- A small Garim-drawn card in a screen corner, no sound, neutral colours,
  shown when a meeting app starts using a video device other than Garim
  Camera. (OS notifications are hidden during full-screen meetings.)
- "Zoom이 일반 카메라를 사용 중입니다. 마스크 없이 나가고 있습니다."
  Actions: 바꾸는 방법 · 닫기. When Garim Camera is not installed yet:
  "Garim Camera 설치가 아직 끝나지 않았습니다." with 설치 계속하기.
- Closing it silences the notice for that app until the next meeting. A
  per-app "do not notify" list is added to Settings only if users ask.
- The monitor observes device state only; it never opens another device.

## 7. Settings (one screen)

| Setting | Values |
| --- | --- |
| 사람은 있는데 얼굴을 못 찾을 때 | 화면 전체를 강하게 흐리기 (default) / 화면 전체를 단색으로 / 그대로 보여주기 |
| 가리는 범위 | 넉넉하게 (default) / 딱 맞게 / 아주 넉넉하게 |
| 성능 | 자동 (default) / 배터리 절약 / 고화질 |
| 언어 | 시스템 언어 따르기 (default) / each shipped language by its own name |
| 로그인할 때 자동으로 시작 | on |
| 새 버전 자동 확인 | off; "가림이 인터넷을 쓰는 유일한 경우입니다" |
| Garim Camera | status · 고치기 · 제거 (disabled while an app is connected) |
| Footer | version · licences · diagnostics |

Camera choice appears only when more than one usable camera exists.
A brief face loss always holds the mask; the grace period is not a setting.

## 8. Language and accessibility

- The UI follows the system language; locale negotiation picks the best
  match and falls back to English. No language question in first run.
- All strings live in Fluent files, `i18n/<locale>/*.ftl`, with `en` as
  source and fallback. No literal UI text or string concatenation in code.
  "Garim Camera" and app names are not translated.
- Built for many languages: Fluent plurals, layouts tolerant of 40% longer
  text, right-to-left kept possible, fonts loaded per script, a
  pseudo-locale in CI.
- Tray tooltip and accessible name equal the state sentence. The preview
  has a text equivalent ("마스크를 씌운 화면이 나가고 있습니다").
- Polite announcements only. Every control has a name, a selected state and
  a visible focus ring; segmented controls and swatches are single tab
  stops with arrow keys.
- Text follows display scaling and a high-contrast theme exists.

## 9. What other people see

| Situation | Picture |
| --- | --- |
| Start-up, device change, error | Neutral frame, no text |
| Face found | Scene with the cover on every face |
| Brief loss | Cover held and enlarged |
| Person present, face not found | Whole picture strongly blurred (default), solid frame, or as is |
| Nobody in the picture | The scene with the background effect |
| Garim not running | Icon and "가림이 실행 중이 아닙니다" |

## 10. Behaviour requirements raised by the reviews (need ADRs)

1. Garim Camera stays enumerable when Garim is not running and across
   reboots; the driver emits the "not running" frame.
2. A consumer connecting starts the host where the OS allows it.
3. When the last consumer disconnects, the physical camera is released
   immediately; on macOS the monitor re-checks after release.
4. The normal-camera monitor watches every video device other than Garim
   Camera, including hot-plugged ones.
5. Wake from sleep sends the neutral frame until the first processed frame.
6. Windows: decide whether the installer registers the driver (removes the
   in-app install step and a second UAC prompt).
7. Linux: PipeWire works for Firefox only today; Zoom and Chrome need the
   v4l2loopback path, offered just in time.
8. Register start at login only after Garim Camera is installed.

## 11. Build order

1. Main window: preview, three controls, state line.
2. Setup line with just-in-time help; native tray menu; notice card.
3. Settings; face-not-found setting; backgrounds.
4. i18n, accessibility pass, Help pages.
