# Garim UI specification

Status: draft v1 (before red-team review). Owner decisions still open are
marked **DECISION**.

## 1. Who uses it and when

- A student five minutes before an online lecture, or an employee joining a
  group call, who does not want their face shown. Not technical. Often
  anxious: the cost of one exposed frame is social, not technical.
- Daily use must need zero interaction: the app wakes when a meeting app
  opens "Garim Camera" and sleeps when it closes.
- Interaction happens in three moments: first run (install + approve the
  virtual camera, select it in the meeting app), a quick look before a call
  ("what do others see?"), and a mid-call adjustment without leaving the
  meeting window.

## 2. Usability goals (testable)

| ID | Goal | Measure |
| --- | --- | --- |
| G1 | Always know at a glance whether I am covered and what others see | State readable from the tray icon alone; preview shows the exact output frame |
| G2 | Zero steps in daily use | No window opens during a normal call |
| G3 | First run succeeds in under 3 minutes | New user reaches "Zoom is using Garim Camera" without external help |
| G4 | The classic mistake is caught | If a meeting app opens the physical camera instead of Garim Camera, the user is told within 2 s |
| G5 | Mid-call change in two clicks | Tray popover: mode, colour, background, cover-everything |
| G6 | No ambiguous state | Every state has an icon shape, a colour and a text label; none is "probably fine" |

## 3. States the UI must express

Pipeline state (from `garim-core`) crossed with app lifecycle:

| UI state | Meaning | Tray icon (shape + colour) | Label (ko / en) |
| --- | --- | --- | --- |
| Idle | No app is reading Garim Camera; physical camera closed | Outline mask, neutral | 대기 중 / Idle |
| Warming | A consumer connected; shutter frame is being sent | Outline mask + dots, neutral | 준비 중 / Starting |
| Covering | Face found and covered | Filled mask, accent | 가림 중 / Covering |
| Extended cover | Face partly lost; cover enlarged or held | Filled mask + ring, accent | 가림 유지 중 / Holding cover |
| Full cover | Face lost or pipeline error; whole frame covered | Filled square, accent | 화면 전체 가림 / Full cover |
| Paused | User paused; paused frame is sent | Pause glyph, neutral | 일시정지 / Paused |
| Attention | Needs the user: driver not approved, permission denied, wrong camera in use | Mask + badge, warning | 확인 필요 / Needs attention |

There is no state in which the raw camera image is sent. "Off" does not
exist; to show their real face a user selects the physical camera in the
meeting app (the onboarding says so explicitly).

## 4. Surfaces

### 4.1 Tray icon and popover (primary surface)

- Left click opens a compact popover (not only a menu): 
  - status line with state label and the consuming app name
    ("가림 중 · Zoom");
  - small live preview of the **output** frame (only while the popover is
    open);
  - cover mode chips: 3D mask, Blur, Mosaic, Emoji;
  - six colour swatches (white, beige, pink, blue, sky blue, black),
    enabled when mode is 3D mask;
  - background: Off / Blur / Image (last used);
  - "Cover everything" toggle (manual full cover);
  - Pause, Open Garim, Settings, Quit.
- Right click: plain menu with the same commands (also the Linux fallback,
  where AppIndicator only supports menus).
- Changes apply immediately; no Apply button.

### 4.2 First-run guide (five steps, resumable)

1. **Welcome and promise**: processed on this device, nothing sent, no
   account. One screen, one button.
2. **Camera**: OS permission prompt, pick the physical camera, and show the
   covered preview immediately so the first thing the user sees is a
   covered face.
3. **Virtual camera**: install and approve. OS-specific:
   - macOS: "Open System Settings" button, annotated picture of the exact
     pane for the detected macOS version (13–14, 15, 26), live detection of
     approval and automatic advance.
   - Windows: UAC prompt explanation before it appears; installs DirectShow
     and Media Foundation cameras.
   - Linux: detect v4l2loopback / PipeWire; show the exact command to load
     the module with a copy button; never run sudo for the user.
4. **Select Garim Camera in your meeting app**: tabs for Zoom, Meet, Teams,
   Webex, Discord with three-line instructions each; live confirmation when
   a consumer connects ("Zoom is using Garim Camera"). Includes the note
   "To show your real face, switch back to your normal camera in the
   meeting app."
5. **Preferences**: start at login (default on), check for updates
   (default off, explained as the only network use), proctoring warning
   acknowledged ("exam software may reject virtual cameras").

Each step can be skipped; unfinished steps appear as a checklist strip in
the main window and as the Attention tray state.

### 4.3 Main window (preview and look)

- Left: large preview of the exact output frame, captioned "상대방에게
  이렇게 보입니다 / This is what others see". Mirror toggle (mirrored by
  default for self-view; the output itself is not mirrored).
- Right: Look panel — cover mode, colour, mask size margin, background
  (Off / Blur / built-in images / "Choose image…"), camera picker.
- Top: state banner (state label + consuming app + checklist strip when
  setup is incomplete).
- Bottom: Pause, Cover everything, Settings.
- The preview renders only while the window is visible.
- Opening the window while idle starts a local preview session (physical
  camera on, LED on) and says so: "미리보기 중 — 카메라가 켜져 있습니다".

### 4.4 Settings

- **Cover**: hold time after the face is lost (Short / Normal / Long),
  cover margin, "Cover other faces too" (default on), what full cover looks
  like (blurred scene / solid colour).
- **Background**: default mode, image library, import.
- **Camera**: device, resolution, frame rate.
- **Performance**: Auto / Battery saver / High quality; use GPU when
  available; shows the active inference device.
- **Shortcuts**: global hotkeys, off by default; suggested: toggle full
  cover, cycle cover mode, pause.
- **General**: language, start at login, update check, theme.
- **Virtual camera**: status, repair, uninstall.
- **About**: version, licences, third-party notices, "Copy diagnostic log"
  (logs contain no images).

### 4.5 Notifications

| Event | Channel | Text (ko) | Action |
| --- | --- | --- | --- |
| Meeting app opened the physical camera, not Garim Camera | OS notification + tray Attention | "Zoom이 일반 카메라를 사용 중입니다. 얼굴이 그대로 보입니다." | "가림 카메라로 바꾸는 방법" |
| Garim Camera started | Tray icon change; OS notification only the first three times | "가림 시작 · Zoom" | — |
| Full cover lasted more than 5 s | Tray icon + popover text only | "얼굴을 찾지 못해 화면 전체를 가리고 있습니다" | "조명/거리 도움말" |
| Virtual camera not approved / removed | OS notification + Attention | "가림 카메라가 꺼져 있습니다" | "설정 열기" |
| Quality reduced (3D mask -> 2D) | Popover text only | "성능에 맞춰 단순한 마스크로 전환했습니다" | "성능 설정" |
| Update available | Popover + Settings badge | "새 버전이 있습니다" | "업데이트" |

Notifications never contain images.

### 4.6 Substitute frames (what other people see)

- **Shutter (warming)**: neutral soft gradient, no text.
- **Full cover**: heavily blurred scene by default (keeps the call looking
  natural); solid colour as an option.
- **Paused**: neutral frame; optional user text (default empty).
- No logo or product name by default. **DECISION**: optional small
  "Garim" label, off by default.

### 4.7 Diagnostics panel (hidden behind About)

Per-stage milliseconds, FPS, inference device, state machine state, driver
status. No frames.

## 5. Interaction rules

- Every control change is live and reversible; nothing needs a restart
  except language.
- Destructive or exposing actions do not exist in the UI: there is no raw
  passthrough, no "disable cover" toggle. **DECISION** (recommended as
  written).
- State changes are announced to screen readers through a polite live
  region; full cover and attention use an assertive one.
- All state indicators combine shape, colour and text.
- Keyboard: every control reachable by Tab; popover closes on Esc.
- Text scales with the OS setting; layouts tolerate 40% longer strings.
- Korean UI font is bundled (Pretendard, OFL-1.1).

## 6. Build order

1. Main window preview + mode switch (developer use).
2. Tray icon/popover, first-run guide, notifications.
3. Colour, background library, substitute frame options.
4. Settings completeness, shortcuts, i18n, accessibility audit.
