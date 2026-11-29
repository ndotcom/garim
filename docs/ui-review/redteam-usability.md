# Red-team review: usability, learnability, accessibility, platform fit

Target: `docs/ui-spec.md` (draft v1). Sources: the spec, `CLAUDE.md`, report sections 4, 5, 6, 9.
Nothing was built or run; platform claims marked **(unsure)** need a prototype before they are relied on.

Severity: **Blocker** = the user cannot get a covered face into a meeting, or is exposed without knowing. **Major** = likely abandonment, wrong mental model, or an excluded user group. **Minor** = friction.

Personas: (a) macOS first-timer, (b) Windows 10 without admin, (c) Fedora + Secure Boot + Firefox, (d) returning user, lecture in 2 minutes, (e) screen reader, (f) keyboard only, (g) colour-vision deficiency, (h) 13" at 150% with full-screen meeting, (i) wants real face for one meeting, (j) wants to stop using Garim.

---

## Findings, by priority

### Blockers

**1. Windows without admin dead-ends at the UAC prompt (b)**
- Scenario: student on a school laptop reaches step 3; UAC asks for an administrator password they do not have.
- What goes wrong: §4.2 has no branch. The report says both Windows paths need HKLM registration at install. The user cancels, the guide either loops or is skipped, and the tray shows Attention forever on a product that can never work on this PC.
- Fix: preflight at the Welcome step (token is not elevatable). Replace step 3 with one screen: "이 PC는 관리자 권한이 있어야 가림 카메라를 설치할 수 있습니다." Two buttons: "관리자에게 보낼 안내문 복사" (what is installed, why, publisher, file names) and "닫기". Do not show the Attention badge for this case; show "설치되지 않음" in the main window only. If the browser-extension or OBS-camera fallback from report §4 is ever adopted, this is where it is offered.

**2. macOS approval has at least four undocumented failure exits (a)**
- Scenario: user opens Garim from the DMG or Downloads; or is on macOS 26 where the report notes activation can sit at "activated waiting for user" with no prompt; or is a standard (non-admin) account; or the Mac is MDM-managed.
- What goes wrong: the spec only describes the success path ("live detection of approval and automatic advance"). Activation fails outright outside /Applications (report §4), the user stares at an annotated picture of a toggle that is not there, and "automatic advance" never fires.
- Fix: (i) step 0, before anything else: if the bundle is not in /Applications, show only "가림을 응용 프로그램 폴더로 옮겨야 합니다" + "옮기고 다시 열기". (ii) Step 3 gets a 30 s timeout state with text chosen from the activation error: "토글이 보이지 않나요?" → "다시 요청" button (re-submit the activation request) and the text path "시스템 설정 > 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램" per version. (iii) State up front: "Mac 암호(관리자)를 입력해야 합니다". (iv) If approval is blocked by policy, say so and stop, as in finding 1.

**3. Linux step 3 gives a command that fails on the target distro, and the result is invisible to Firefox anyway (c)**
- Scenario: Fedora, Secure Boot on, Firefox. User copies the modprobe command.
- What goes wrong: the module is not installed (not in the default Fedora repos as far as I know — unsure), so the command prints "Module not found"; after installing it, Secure Boot rejects the unsigned module; MOK enrolment needs a reboot and a firmware screen. Even on success, the report says Firefox's PipeWire backend does not list v4l2loopback devices. A plain `modprobe` also does not survive reboot or a kernel update, which produces the "it worked yesterday" case. "Under 3 minutes" is not reachable on this path.
- Fix: make the PipeWire node the default Linux path: "설치할 것이 없습니다" and auto-advance. Offer v4l2loopback only as "Zoom 데스크톱 앱 등 일부 앱용 (고급)". For that path, detect and show one of four states instead of one command: module not installed (distro package name), installed but not loaded (command + persistence file), Secure Boot blocking (explain MOK, warn "재부팅 필요, 약 15분"), loaded. Per-app note in step 4: "Firefox: 설치 없이 작동 / Zoom 앱: 고급 설치 필요".

**4. The "primary surface" does not exist or is hidden by default on three desktops (c, d, h)**
- Scenario: Fedora GNOME (no tray without an extension); Windows 11 (new tray icons start in the overflow flyout); MacBook with a notch and a full menu bar (the icon is silently dropped, no overflow).
- What goes wrong: G1 ("state readable from the tray icon alone") and G5 fail on a default install. The spec never says what launching Garim a second time does, so a user who cannot find the icon has no way in.
- Fix: (i) Add to §4: "Launching Garim while it is running opens the main window. The main window offers every command the popover offers." (ii) On Linux, check for a StatusNotifier host at start; if absent, show once: "이 데스크톱에는 트레이가 없습니다. 앱 목록에서 가림을 열면 이 창이 나옵니다." (iii) Windows 11 / macOS: add one line with a picture on the final first-run screen: "아이콘을 항상 보이게 하기" (drag out of the overflow / remove other menu-bar items). (iv) Reword G1 so it does not depend on the tray alone.

**5. "Garim Camera is not in the list" is unhandled, and step 4 waits forever (a, b)**
- Scenario: Zoom or Teams was already running during install; or the app is one the report lists as broken with OBS-style cameras (New Teams, Webex, Discord).
- What goes wrong: many meeting apps enumerate cameras at start. Step 4 gives three lines per app and a live confirmation that never arrives. No timeout, no next action.
- Fix: first line of every tab: "회의 앱이 켜져 있었다면 완전히 종료한 뒤 다시 여세요 (트레이 아이콘도 종료)." After 60 s without a consumer show "아직 연결되지 않았습니다" with three checks: restart the app; browser — reload the tab and allow the camera; "이 앱은 아직 지원이 불안정합니다" for apps on a bundled known-issues list. Add tabs "브라우저(기타)" and "다른 앱". For the Korean locale consider 웨일온 and 카카오톡 (my judgement, not from the report).

**6. The wrong-camera alert uses the one channel that is muted during meetings (all)**
- Scenario: user joins full screen or shares their screen; the meeting app picked the built-in camera.
- What goes wrong: Windows 11 turns on Do Not Disturb automatically for full-screen apps; macOS Focus and screen-sharing suppress banners; macOS requires notification permission, which the first-run guide never requests, so a denied or never-asked permission kills G4 silently. The tray badge is hidden (finding 4). The text names the app ("Zoom이 …"), but the report says the macOS signal has no PID and has false positives that need debounce and re-check, so "within 2 s" and the app name are both unreliable there.
- Fix: (i) Request notification permission in the guide with the reason "얼굴이 그대로 나갈 때 알려 드리기 위해서입니다"; show its status in the checklist. (ii) Add a second channel: a small always-on-top Garim alert window with a sound, used only for this event (whether it can appear over another app's full-screen Space on macOS and on Wayland is **unsure** — prototype first). (iii) Fallback text when the app is unknown: "다른 앱이 일반 카메라를 사용 중입니다. 얼굴이 그대로 보일 수 있습니다." (iv) Change G4 to per-OS targets (Windows 2 s; macOS/Linux "after debounce, ≤ 5 s"). (v) Teach the cheaper check in step 4: "회의에 들어가기 전, 회의 앱 미리보기에 가려진 얼굴이 보이는지 확인하세요."

**7. "It worked yesterday" has no fast path, and a non-running host is an undefined state (d)**
- Scenario: lecture in 2 minutes. Zoom shows a grey gradient or nothing. Causes: user chose Quit last week; login item disabled; OS update removed the driver; camera permission reset; Linux module not loaded after reboot.
- What goes wrong: the shutter frame has "no text" by design, so neither the user nor Garim explains anything. Repair sits at Settings → Virtual camera → repair. The spec does not say whether a consumer connecting starts the host. On the Linux PipeWire path the device disappears when Garim is not running, so the meeting app may fall back to the real camera — exposure caused by Quit.
- Fix: (i) Specify: "When a consumer connects and the host is not running, the host is started" (per-OS mechanism to be decided; where impossible, say so in the Quit dialog). (ii) Rename Quit to "가림 종료" with a confirmation: "종료하면 회의 앱에는 빈 화면이 나갑니다." and, on Linux/PipeWire: "종료하면 가림 카메라가 사라지고 회의 앱이 일반 카메라로 바뀔 수 있습니다." (iii) One "문제 해결" button in the state banner and the tray menu that runs checks in order (driver present → camera permission → physical camera opens → consumer connected → another app on the physical camera) and shows only the first failure with one action button.

### Major

**8. "Needs attention" mixes "your face is visible now" with "you skipped a step" (d, g)**
- What goes wrong: skipping any step, including Preferences, raises Attention (§4.2). The badge is then permanently on for many users, so the one event that matters looks the same as a to-do item.
- Fix: split into **얼굴 노출 경고 / Face visible** (only wrong-camera) and **설정 필요 / Setup needed** (only steps 2–3: camera permission, driver). Steps 4–5 never raise a tray state.

**9. Seven tray states cannot be told apart at 16–22 px, and colour is not available everywhere (g, h)**
- What goes wrong: "filled mask" vs "filled mask + ring", and "outline mask" vs "outline mask + dots" differ by 1–2 pixels at 16 px. macOS menu-bar icons are normally monochrome template images; GNOME/KDE may recolour symbolic icons; so "accent" vs "neutral" vs "warning" may not render at all. Extended cover requires no user action, so it should not have its own icon.
- Fix: five glyphs with distinct silhouettes, readable in one colour: hollow mask (camera off), solid mask (face covered), solid rectangle (whole picture hidden), dot-badge mask (setup needed), triangle with "!" (face visible). Warming and Extended cover become sub-text of "covered"; Paused merges into "whole picture hidden". See the revised list below.

**10. Pause / Cover everything / Full cover / Holding cover are four names for overlapping things (all)**
- What goes wrong: in every other camera tool "일시정지/Pause" means "filter off", so a user looking for the missing Off switch will press it expecting their real face, and an anxious user will avoid it fearing exposure. "가림 유지 중 / Holding cover" does not say the cover is enlarged; it reads as a synonym of "가림 중". The spec gives no Korean label for the "Cover everything" toggle or the "Extended cover" state name, and "Full cover" (automatic state) vs "Cover everything" (manual toggle) differ only by wording.
- Fix: one manual control, **"화면 전체 가리기 / Hide whole picture"**; state label **"화면 전체 가리는 중 / Whole picture hidden"** with a reason line: "직접 켬" / "얼굴을 찾는 중" / "카메라를 열 수 없음". Remove Pause from v1; if the camera-off variant is needed, label it by effect: "카메라 끄기 (빈 화면 보내기) / Camera off (send blank picture)". Drop "가림 유지 중" as a label; show "얼굴이 잘 안 보여 넓게 가리는 중" as secondary text only.

**11. No off switch: the only path to a real face is one sentence in a guide seen a month ago (i)**
- Scenario: interview where a real face is required.
- What goes wrong: the user looks for Off in Garim, finds Pause and Quit (both send a blank picture), concludes Garim "took over the camera". They do not know the physical camera's name in the meeting app list. On Linux a V4L2 device can be streamed by one process, and some Windows cameras behave the same (**unsure** how common), so if Garim still holds the camera during cooldown or a preview session the meeting app reports "camera in use". After switching, Garim fires "얼굴이 그대로 보입니다" at a user who did it on purpose. Next week the meeting app still remembers the real camera.
- Fix: permanent item in the popover/menu and main window: **"내 얼굴 그대로 보이기… / Show my real face…"**. It opens a three-line guide with the literal device name ("회의 앱 카메라 목록에서 'Integrated Webcam'을 고르세요. 다시 가리려면 'Garim Camera'를 고르세요."), releases the physical camera immediately, and suppresses the wrong-camera alert for this session only, replacing it with a calm status "지금은 일반 카메라입니다 (얼굴 보임)". The next session alerts again with buttons "의도한 것입니다" / "바꾸는 방법".

**12. Mid-call change "in two clicks" is not reachable with the meeting app full screen (h)**
- What goes wrong: the taskbar/menu bar is hidden; global hotkeys are off by default; on Wayland global hotkeys are generally unavailable to ordinary apps (**unsure** per compositor). Clicking a custom popover window may activate Garim and, on macOS, pull the user out of the full-screen Space (**unsure**).
- Fix: (i) Teach the always-available panic control in step 4 and in help: "급할 때는 회의 앱의 '비디오 중지'가 가장 빠릅니다." (ii) Offer exactly one hotkey as a checked-by-default option on the last first-run screen: "단축키로 화면 전체 가리기 (Ctrl+Shift+H)", with conflict detection; show the key next to the toggle. (iii) State in the spec that G5 is measured with a windowed meeting app, or drop the claim.

**13. The tray popover with live preview is three different products across OSes (all)**
- What goes wrong: Linux AppIndicator is menu-only (spec admits it), so Linux loses preview and swatches. On Windows/macOS the popover must be a hand-positioned borderless egui window: dismissal, multi-monitor DPI, focus return and screen-reader exposure all have to be built, and Wayland does not let a client place a window at screen coordinates. The spec also does not say whether opening the popover while idle turns the physical camera and LED on.
- Fix: declare the native menu the baseline on all three OSes (state line, 화면 전체 가리기, mode submenu, 내 얼굴 그대로 보이기…, 가림 열기, 문제 해결, 종료). The popover is an enhancement on Windows/macOS only, after a week-1 prototype. Add: "The popover never starts the camera; when idle it shows the last settings and a '미리보기 켜기' button."

**14. Screen-reader users cannot verify coverage, and the announcement rules will be either silent or hostile (e)**
- What goes wrong: G1 is defined by an icon and a video preview. With no window open there is no accessibility tree to hold the "live region" §5 relies on; announcing would need OS notifications or platform announce calls (whether egui/AccessKit exposes those is **unsure**; AccessKit's Linux/Orca coverage in eframe is also **unsure**). "Full cover uses an assertive region" means every lean out of frame interrupts the lecture audio. Custom-painted swatches and chips have no names or selected state unless written explicitly. The annotated System Settings picture has no text equivalent.
- Fix: (i) Tray tooltip/accessible name always equals the state sentence. (ii) A text status line beside the preview, e.g. "얼굴: 마스크(흰색)로 가림 · 배경: 흐림 · 사용 앱: Zoom", and a menu command "상태 읽기". (iii) Assertive only for "얼굴 노출 경고"; whole-picture-hidden is polite, announced once after 5 s. (iv) Every guide picture has the full text path. (v) Add "NVDA, VoiceOver, Orca smoke test of first run" to build step 2, not step 4.

**15. Keyboard-only users have no defined route to the popover (f)**
- What goes wrong: "every control reachable by Tab" covers inside a window only. Whether keyboard activation of the tray icon (Win+B, Enter) reaches the app as a click through the tray library is **unsure**; focus on open and focus return on Esc are unspecified; swatches need arrow-key behaviour.
- Fix: rely on finding 4 (relaunch opens the main window, which has every command). Spec: focus lands on the state line when the popover/window opens; chips and swatches are single tab stops with arrow keys; Esc returns focus to the previous app; focus ring ≥ 2 px with 3:1 contrast.

**16. Uninstall is ambiguous, incomplete, and ends in silent exposure (j)**
- What goes wrong: "Settings → Virtual camera → uninstall" does not say whether it removes the driver or the app. Dragging the app to the Trash/removing via Apps leaves the login item, config, imported background images, models, and on Linux the module configuration. Meeting apps that had Garim Camera selected fall back to the real camera at the next meeting, with no Garim left to warn.
- Fix: rename to "가림 카메라 제거 (드라이버만)" and add General → "가림 완전히 제거…" with a checklist (driver, 로그인 시 시작, 설정·배경 이미지 [checkbox], Linux: the commands to undo). Final screen: "제거 후에는 회의 앱이 일반 카메라를 사용합니다. 다음 회의부터 얼굴이 그대로 보입니다."

**17. Step 4 makes the user test inside a real meeting (a, b)**
- What goes wrong: with five minutes to a lecture, the easiest "meeting" is the real one; a wrong pick exposes the face to the class during setup.
- Fix: before the app tabs, a self-test: Garim opens its own virtual camera as a consumer and shows "가림 카메라 작동 확인됨". Each tab then points to the app's no-meeting preview (Zoom: 설정 > 비디오; Meet: 참여 전 대기 화면; Teams: 설정 > 장치) with the line "회의에 들어가기 전에 여기서 확인하세요."

**18. First run: unannounced OS prompts, loose skip rules, and a 3-minute goal that only fits one OS (a, b, c)**
- What goes wrong: on macOS the user meets Gatekeeper, camera permission, extension approval + password, notifications (finding 6) and the system "background item added" notice from the login item — five interruptions, none previewed. "Each step can be skipped" lets the user skip the two steps without which nothing works. The exam warning is the last item on the last screen.
- Fix: Welcome lists what will appear: "시스템이 3번 물어봅니다: 카메라, 가림 카메라 설치, 알림." Steps 2–3 get "나중에 하기" (closes the guide, state = 설정 필요), not "건너뛰기". Step 5 becomes a final "완료" screen with the toggles pre-set, no acknowledgement checkbox; the exam line moves to Welcome: "시험 감독 프로그램은 가상 카메라를 거부하거나 부정행위로 볼 수 있습니다." Replace G3 with per-OS targets: Windows admin 3 min; macOS 5 min; Linux PipeWire 2 min; Linux v4l2loopback "not timed, may need reboot".

**19. "Cover other faces too" is an exposing toggle the spec says cannot exist (all)**
- What goes wrong: §5 states no exposing action exists; this toggle exposes a family member when off. Without recognition (invariant 2) "my face" vs "other faces" can only mean largest/first, which flips when the user leans away.
- Fix: remove the toggle from v1; all detected faces are always covered. If kept, it needs an ADR and the label "가장 큰 얼굴만 가리기 (다른 사람 얼굴이 보일 수 있음)".

**20. Settings the user cannot evaluate (all)**
- What goes wrong: "hold time: Short/Normal/Long" reads as "how soon my face comes back", which is false in both directions. "Cover margin" (Settings) and "mask size margin" (Look panel) look like the same control in two places. "Auto / Battery saver / High quality", "use GPU", resolution and frame rate describe mechanisms.
- Fix: hold time → "얼굴을 놓쳤을 때 화면 전체를 가리기까지: 바로 / 보통 / 천천히" with helper text "어느 쪽이든 얼굴은 보이지 않습니다. '바로'는 고개를 숙일 때 화면 전체가 더 자주 가려집니다." One margin control only, in the Look panel, as "가리는 범위: 딱 맞게 / 넉넉하게 / 아주 넉넉하게", shown live on the preview. Performance → "자동(권장) / 배터리 절약 — 움직임이 덜 부드러움 / 고화질 — 배터리·팬 소음 증가". Move GPU toggle, inference device, resolution and frame rate to Diagnostics.

**21. Camera failures are reported as "can't find your face" (d)**
- What goes wrong: privacy shutter closed, laptop camera kill key, camera unplugged or held by another app all end in Full cover with "얼굴을 찾지 못해…" and a lighting/distance help link. §4.5 has no row for camera open failure or hot-unplug.
- Fix: add rows: "카메라를 열 수 없습니다 — 다른 앱이 사용 중이거나 연결이 끊겼습니다" (action: 카메라 선택) and, when frames are uniformly dark, "카메라 화면이 검게 나옵니다 — 카메라 덮개나 카메라 끄기 키를 확인하세요". Both set the reason line of finding 10.

**22. Update prompts arrive at the worst moment and updates are off for everyone by default (d)**
- What goes wrong: "새 버전이 있습니다 → 업데이트" sits in the popover the user opens just before a call. Replacing a driver that a meeting app has loaded may require restarting that app or fail (**unsure** per OS). With the check off by default, most users never update, while the report shows macOS moves the approval UI between releases.
- Fix: hide the update action while a consumer is connected; button text "업데이트 (약 1분, 회의 앱을 다시 시작해야 할 수 있음)" with "나중에". In "문제 해결" add a one-shot "새 버전 확인 (이번 한 번만 인터넷 사용)".

**23. Alert fatigue and raw process names (all)**
- What goes wrong: any app that opens the physical camera (camera app, face login, QR scan, Photo Booth) triggers "얼굴이 그대로 보입니다". The user disables Garim notifications in the OS and loses the real alert. Browser meetings show helper process names ("Google Chrome Helper", a WebKit GPU process) in "가림 중 · …"; Linux v4l2loopback gives no name at all.
- Fix: alert actions "이 앱은 알리지 않기" / "바꾸는 방법"; ignore infrared cameras; bundle a process-name → display-name table (unknown → omit the app: "가림 중").

### Minor

**24. Mirrored preview captioned "This is what others see" (a, i)** — The caption is false while mirror is on; background images with text look reversed and users go looking for a flip setting. Fix: caption follows the toggle: on = "거울 보기 · 상대방에게는 좌우가 반대로 보입니다", off = "상대방에게 이렇게 보입니다".

**25. Product name and verb collide; device name is inconsistent (all)** — "가림 중", "가림 시작", "가림 카메라가 꺼져 있습니다" use 가림 as verb and brand; the spec writes both "Garim Camera" and "가림 카메라", but meeting apps show one literal string. "대기 중 / Idle" does not answer "am I safe?"; "꺼져 있습니다" implies the user turned it off. Fix: one device string, "Garim Camera", always quoted literally. Idle → "쉬는 중 · 카메라 꺼짐 / Resting — camera off". Starting → "준비 중 · 얼굴은 보이지 않습니다". Covering → "얼굴 가리는 중 / Face covered". Driver missing → "가림 카메라를 사용할 수 없습니다 — 다시 설치가 필요합니다" with action "고치기".

**26. Language (all)** — Language is the only setting that needs a restart, and it lives in Settings → General behind labels the user may not read. egui redraws every frame, so live switching should cost nothing. Fix: "한국어 / English" switch on the Welcome screen and in the tray menu; drop the restart exception.

**27. egui text limits (e, h)** — All **unsure**, to verify on egui 0.37: Korean IME composition in text fields (history of problems across OSes); Pretendard has no Hanja/Japanese/Chinese glyphs and egui has no system font fallback, so camera names, app names and file paths can render as boxes; egui follows the display scale factor but probably not the separate OS text-size setting or high-contrast mode; emoji render monochrome. Fix: remove the free-text field on the paused frame from v1 (or offer presets); add a CJK fallback font or elide unrenderable names; add an in-app "글자 크기" control and a high-contrast theme; change §5 to "text scales with display scaling and the in-app size setting".

**28. Colour swatches (g)** — Beige/pink and blue/sky blue are close pairs; selection is presumably a coloured border. Fix: show the name of the selected colour as text ("색: 하늘색"), a check mark on the selected swatch, and a tooltip/accessible name on each.

**29. Main window density and the LED (h)** — At 150% a 13" panel is about 1280×720 logical px; preview + Look panel + banner + checklist + bottom bar will not fit side by side with Korean strings 40% longer. Opening the window lights the camera LED with no request. Fix: minimum window 720×480 logical; below 900 px wide the Look panel moves under the preview and the checklist collapses to one line "설정 2개 남음". The preview auto-starts only when the user opened the window; windows opened by the app (first run resume, error) show "미리보기 켜기".

**30. Help has no home (d)** — Notification actions link to help topics, but no surface has a Help entry; "Copy diagnostic log" has no destination and may contain device names and user paths. Fix: "도움말" in the tray menu and main window, bundled offline, starting with five cases (목록에 없음, 빈 화면, 화면 전체가 계속 가려짐, 얼굴이 그대로 보임, 실제 얼굴 보이기). "문제 신고" opens the browser. Show the log text before copying and replace the home directory with `~`.

---

## Top 5 changes I would require before building

1. **Preflight and failure branches for step 3 on every OS** (findings 1, 2, 3, 5): no admin, not in /Applications, approval stuck, Secure Boot, device not listed. Each gets a named state, a text, and one action. PipeWire is the Linux default.
2. **Stop treating the tray as the primary surface** (4, 13, 15): relaunch opens the main window; the main window has every command; native menu is the baseline; the popover is an optional enhancement after a prototype.
3. **Separate exposure from setup, and give exposure a channel that survives Do Not Disturb** (6, 8, 23): two states, notification permission requested in the guide, always-on-top alert, wording without an app name when unknown.
4. **Collapse the state and wording set** (9, 10, 25): five tray glyphs, one manual control "화면 전체 가리기", no "Pause", no "Holding cover".
5. **Add the two missing exits: "문제 해결" and "내 얼굴 그대로 보이기…"** (7, 11, 16): a one-button diagnosis, a defined behaviour when the host is not running, an explicit real-face guide that releases the camera, and an uninstall that says what happens next.

---

## Proposed revised state list

| Tray glyph (monochrome-safe) | Label (ko / en) | Covers old states | Secondary text |
| --- | --- | --- | --- |
| Hollow mask | 쉬는 중 · 카메라 꺼짐 / Resting — camera off | Idle | — |
| Solid mask | 얼굴 가리는 중 · Zoom / Face covered · Zoom | Warming, Covering, Extended cover | "준비 중 · 얼굴은 보이지 않습니다" / "얼굴이 잘 안 보여 넓게 가리는 중" |
| Solid rectangle | 화면 전체 가리는 중 / Whole picture hidden | Full cover, Cover everything, Paused | reason: "직접 켬" / "얼굴을 찾는 중" / "카메라를 열 수 없음" |
| Mask with dot badge | 설정 필요 / Setup needed | Attention (driver, permission) | first failing check + "고치기" |
| Triangle with "!" | 얼굴 노출 경고 / Face visible | Attention (wrong camera) | "다른 앱이 일반 카메라를 사용 중입니다" |

Not a tray state: "지금은 일반 카메라입니다 (얼굴 보임)" after the user used "내 얼굴 그대로 보이기…" (status text only, hollow mask glyph).

## Proposed revised first-run flow

0. **Preflight (no screen unless it fails)**: language switch visible; macOS in /Applications; Windows can elevate; Linux PipeWire/tray host present. Failures stop here with one action.
1. **약속 + 예고**: on-device, no account; "시스템이 3번 물어봅니다"; exam-software warning line. One button.
2. **카메라**: permission, pick camera, covered preview. Denied → button to the OS privacy pane.
3. **가림 카메라 설치** (required; "나중에 하기", not skip): per-OS, with timeout and failure texts. Linux: nothing to install on the PipeWire path.
4. **자체 확인**: Garim reads its own virtual camera → "가림 카메라 작동 확인됨". Notification permission requested here with the reason.
5. **회의 앱에서 선택** (optional): "회의 앱을 완전히 종료 후 다시 열기"; per-app no-meeting preview; 60 s timeout help; "급할 때는 '비디오 중지'"; "실제 얼굴을 보이려면 …".
6. **완료**: toggles pre-set (로그인 시 시작 on, 업데이트 확인 off, 단축키 on), "아이콘을 항상 보이게 하기" picture, 닫기.

Required for a working product: 0, 2, 3. Only those raise "설정 필요".
