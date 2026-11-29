# Red-team review: Garim first run (A current, B proposed, C inline strip)

Read: `docs/ui-spec.md` v3 §5.3, ADR-0004, the three first-run wireframes, report §4. Nothing was run or measured; all times are estimates. OS-behaviour claims I could not verify are marked (unsure).

**Recommendation: ship C (no wizard; a setup strip in the main window) written to B's copy rules.** B is a shorter wizard but still builds the setup flow twice (wizard plus the "Setup needed / 고치기" repair path), and it breaks on Linux, on Windows without admin, and at the macOS approval hand-off. Details and exact copy are in section 4.

## 0. Defects that exist whichever flow ships

1. **The normal-camera notice offers an impossible action before install.** Spec §4 ranks "Normal camera in use" above "Setup needed". Someone who quits after the preview and joins Zoom gets "Garim Camera로 바꾸는 방법" for a device that does not exist. The card needs a not-installed variant (copy in section 5, failure 2).
2. **The preview creates a false "it works".** A covers this with the banner "아직 회의 앱에 적용되지 않았습니다"; B deletes the banner and replaces it with nothing. In C the strip itself still shows steps 2 and 3 as open.
3. **Windows preflight "token can elevate" is the wrong test.** A standard user who knows an admin password (family PC) passes UAC by typing it. Preflight would send them to "관리자에게 보낼 안내문 복사" for no reason. React to the UAC result instead.
4. **"Linux/PipeWire: nothing needed" is true only for Firefox.** Per report §4, Zoom native has no PipeWire camera support and Chrome's PipeWire path is behind a flag. A GNOME user on Zoom or Chrome reaches "pick Garim Camera" and it is not in the list, with no failure Garim can detect.
5. **Login-item timing.** A registers start-at-login at step 2 (camera) and mentions it at step 6. B registers it silently. On macOS 13+ the OS itself announces a newly added login/background item (unsure of the exact wording), so "silent" is not silent, and a half-installed app then starts at every login with a "Setup needed" badge. Register it only when Garim Camera is installed, and say so once.
6. **"The app draws its own notice card, so no notification permission" is platform-dependent.** Spec §5.2 also sends an OS notification; on macOS, without the prompt, that notification is never delivered. On GNOME Wayland a client cannot make a window always-on-top or place it in a corner (unsure for other compositors), so there the OS notification is the only channel (no permission needed on Linux). On macOS, drawing above a full-screen Zoom needs window-collection behaviour that winit/egui may not expose (unsure). Dropping the prompt is right; the card must be proven over full-screen Zoom on macOS first.
7. **The wireframes predate ADR-0004.** "얼굴을 가린 화면만 … 보냅니다" (the "만" is false with "그대로 보여주기" and the nobody-in-picture pass-through), "얼굴이 그대로 나갈 때 알리기 위해", "경고 창으로 알려 드립니다", "급할 때는 … 비디오 중지가 가장 빠릅니다" are anonymity-era copy.
8. **Windows may not need an in-app install step at all.** If Garim ships as an installer that already elevates, registering the DirectShow DLLs and the MF source there removes the second UAC and the whole step. This is a packaging decision I could not find recorded.

## 1. Candidate A (current six steps)

Counts for Welcome, Install and Select are from the wireframes; Camera, Self-test and Done are estimated from the spec text.

| Screen | Sentences / words (어절) | Controls | OS prompts | What is there for the designer, not the user |
| --- | --- | --- | --- | --- |
| 1 Welcome | 12 / ~86 | 3 | 0 | "1 / 6", the three-prompts preview, "계정이 필요 없습니다", the scope paragraph, "맥 기준 약 5분" |
| 2 Camera | ~3 / ~15 | 2–3 | 1 (macOS) | camera picker for people with one camera; a negative banner at the only pleasant moment |
| 3 Install (macOS) | 9 / ~85 | 4 | 2–3 | "macOS 15 기준 안내", "나중에 하면 상태가 '설정 필요'로 표시됩니다", the managed-Mac caveat shown to everyone |
| 4 Self-test + notice | ~3 / ~20 | 1 | 1 (macOS) | "Garim Camera 작동 확인됨": a success report for a test the user did not ask for |
| 5 Select | 11 / ~90 | 8 | 0 | "3초 이상 연결되면 확인 완료로 표시합니다. 1분이 지나면 점검 항목을 보여 드립니다", "이 단계는 선택입니다. 앱마다 한 번씩 확인하세요" |
| 6 Done | ~4 / ~25 | 3–4 | 0 | three preferences, one of which already took effect four screens earlier |

Totals: about 40 sentences and 320 words, 12–14 decision points, of which the user needs three (allow camera, approve install, pick the camera in the meeting app).

Per screen:

- **Welcome.** No decision is made here except language. "시스템이 3번 물어봅니다" is false on Windows (one prompt: UAC; Win32 apps get no per-app camera prompt, and no notification prompt) and on Linux (zero or one), so the block needs three variants per language to stay true. The exam warning puts "부정행위" on the first screen a student sees. "약 5분" tells the person with three minutes to give up.
- **Camera.** The picker is a decision most users cannot evaluate. It matters only when the default is wrong (IR camera, another virtual camera, an iPhone via Continuity Camera).
- **Install.** The instructions are in a window that System Settings then covers. The picture, the four-level path and "다시 요청" are all unreadable at the moment they are needed. "나중에 하기" plus its consequence note is a decision with homework attached.
- **Self-test and notice.** The notification prompt arrives with the reason "얼굴이 그대로 나갈 때 알리기 위해", which is the alarm ADR-0004 removed. A camera filter asking for notifications is a typical "Don't Allow".
- **Select.** "완전히 종료한 뒤 다시 여세요 … 트레이 아이콘도 종료합니다" is shown unconditionally; someone whose lecture app is already open will not quit it. Two exits ("나중에 하기", "다음") mean the same thing. Completion is gated on a 3 s stream, yet the step is optional.
- **Done.** A tax after the goal is reached. "아이콘을 항상 보이게 하기" is a manual OS chore that launching Garim again makes unnecessary.

Abandonment points, most likely first: leaving for System Settings and not coming back (3); the Welcome wall (1); "quit your meeting app" (5); the notification prompt (4).

## 2. Candidate B, attacked

**(a) macOS first-timer.**
- After our "시스템 설정 열기", macOS shows its own alert that the system extension was *blocked*, with its own "Open System Settings" button (macOS 13–15; unsure for 26, where the report notes cases with no prompt at all). B's one line does not prepare the user for the word "차단됨". That sentence is worth more than anything on A's Welcome.
- One line cannot be version-neutral: the location moved 13–14, 15, 26, and on 15 the switch sits behind an ⓘ next to "카메라 확장 프로그램". It is three strings per language.
- The line is hidden behind System Settings exactly while it is needed, and "auto-advances" happens in a window the user is not looking at. If Garim does not come to the front on approval, the user sits in System Settings.
- "Help after ~30 s" fires on the clock while a first-timer is still mid-task (find row, ⓘ, switch, password is plausibly 30–90 s) and is not seen anyway. Trigger on "Garim regained focus and the request is still pending".
- Camera denied cannot be re-prompted; B has no designed state for it.

**(b) Windows.**
- "카메라 허용하고 시작" promises an OS prompt that never appears on Windows or on non-sandboxed Linux. Use a label that is true everywhere: "카메라 켜기".
- With admin: if the binary is unsigned, UAC shows an unknown publisher (unsure of signing status). One sentence before UAC is enough, but see defect 8: the step may be removable.
- Without admin: preflight (before screen 1) dead-ends the user before they have seen the product, so they cannot judge whether asking IT is worth it. Show the preview first; fail at install. Office workers on managed PCs are a stated persona.
- Windows' global "desktop apps may use the camera" switch being off is a camera-open failure B has no line for.

**(c) Linux GNOME.**
- Skipping screen 2 leads straight to defect 4.
- No tray on stock GNOME: after "완료" the app is invisible. B deleted the place where A said so.
- A PipeWire node exists only while its process runs (unsure whether a helper is planned), so "start at login" is functional there, not a preference.
- V4L2 capture is exclusive: if Zoom already holds the camera, screen 1's preview fails.

**(d) Three minutes before a lecture.**
- The swatches plus "다음" put an optional choice on the critical path. Under time pressure people either stall on it or resent it.
- Whether the already-running meeting app sees a newly installed camera without restart varies by app (unsure). B hides "restart the app" in a chip tip the user may never click; it should appear by itself when nothing connects.
- On macOS the approval step alone can consume the three minutes. No design fixes that.

**(e) Screen-reader user.**
- The preview is a picture; "the mask is on" needs a text equivalent announced politely, or a blind user cannot know the product works.
- Auto-advance moves the UI while focus is in System Settings; on return nothing announces the change. The live line needs a polite live region (unsure how completely egui/AccessKit exposes one; AccessKit on Linux is the least proven).
- Chips that reveal text on click need expanded state and focus order; timer-revealed help is never announced.
- egui has no default-button concept: Enter on the primary action must be wired by hand. egui's built-in fonts lack Hangul; without a bundled CJK font (a licence item) screen 1 is boxes.

**(f) Closes halfway.**
- B does not say what opens next time: wizard or main window (spec §5.1 says launching opens the main window). A stored step index goes stale if the user approved the extension while Garim was closed. Re-entry must be derived from facts (permission, driver, first consumer seen), at which point the wizard is only a skin over those checks.
- A macOS request left pending must be re-submitted on relaunch; B has no state for it.
- See defects 1, 2 and 5 for what the abandoning user experiences afterwards.

**Specific questions.**
- *Permission + preview + colours on one screen:* permission and preview belong together (the preview is the reason for the prompt). Colours do not belong on the path, and six swatches under-represent the product (blur, mosaic and emoji exist), so some users conclude "white mask only".
- *"완료" always enabled:* leaving must always be possible, but the label claims completion when nothing was detected, and "고르면 끝입니다" promises an end Garim has not verified. Use a neutral dismiss and let the success line be the completion.
- *No welcome screen as a trust problem:* no. Trust is decided at three OS-owned moments: the camera prompt (put the on-device sentence in the macOS purpose string, where it is read at decision time), the UAC publisher line, and the macOS "blocked" alert. What B does lack is any picture of the result before asking for the camera; a drawn masked silhouette in the empty preview area does that without words.
- *Still unnecessary in B:* the six app chips (30+ strings that rot with every meeting-app release; on Windows the monitor already knows the app name, and the detected name will be "Chrome", not "Meet"), the "다음" button, the separate wizard window, the 30 s timer.
- *Dropped but needed:* camera choice when the default is wrong; a "preparing" state while models load; face-not-found guidance (a dark room gives a first impression of strong blur, not a mask); a language switch for the mismatched-locale user (a corner toggle, not a step); the one-time "Garim waits in the tray" line.
- *Exam-software warning to Help:* consistent with ADR-0004. It is the one deletion with a real cost to the student persona; put it in Help and on the download page.

## 3. A vs B vs C

C: the main window opens on first launch. The state banner slot holds a strip, "1 카메라 켜기 · 2 Garim Camera 설치 · 3 회의 앱에서 선택", with one sentence and one button for the first unmet check. The strip is the "Setup needed: first failing check + 고치기" that spec §4 already requires.

| | A | B | C |
| --- | --- | --- | --- |
| Time to first covered preview (est.) | 40–60 s | ~10 s | ~10 s |
| Time to working in a meeting, macOS (est.) | 4–6 min | 2–3 min | 2–3 min (approval dominates) |
| Same, Windows with admin (est.) | ~3 min | ~1 min | ~1 min; ~30 s if the installer registers the driver |
| Failure recovery | timeouts inside the wizard, plus separate 문제 해결 | just-in-time lines, plus separate 문제 해결 | the strip is the repair UI; one code path for first run, revoked permission, driver removed by an OS update |
| Re-entry after abandonment | resume by step index (stale) | unspecified | none needed: the strip is recomputed from facts at every launch |
| UIs the user learns in the first minutes | 2 | 2 | 1 |
| egui cost | 6 screens × 3 OS × 2 languages, navigation, persistence, separate repair UI | 3 screens, navigation, chips content, separate repair UI | one strip widget over an enum of unmet checks; the main window must render sanely without permission or driver, which it must anyway |

Where C is weaker: the main window is busier than a wizard page, so the strip must be the first focus stop and the Apps list must stay hidden until Garim Camera exists. The macOS hand-off problem (instructions covered by System Settings) is identical in all three.

## 4. The flow I would ship

One window. Strip on top, preview below it, Look panel beside it. No Back, no Next, no step counter. Steps complete by detection.

Strip labels: `1 카메라 켜기 · 2 Garim Camera 설치 · 3 회의 앱에서 선택` / `1 Turn on camera · 2 Install Garim Camera · 3 Choose it in your meeting app`. Corner toggle: `한국어 / English`.

**Preflight, macOS only, at launch if not in /Applications**
- KO: "가림을 응용 프로그램 폴더로 옮겨야 Garim Camera를 설치할 수 있습니다." [옮기고 다시 열기]
- EN: "Garim must be in the Applications folder to install Garim Camera." [Move and reopen]

**Step 1, camera.** Preview area shows a drawn masked silhouette until the camera is on.
- Headline KO: "마스크를 씌운 화면을 회의 앱으로 보냅니다" / EN: "Meeting apps see you with a mask on"
- Sentence KO: "모든 처리는 이 컴퓨터 안에서 합니다." / EN: "Everything is processed on this computer."
- Button KO: [카메라 켜기] / EN: [Turn on camera]
- While loading KO: "준비 중…" / EN: "Getting ready…"
- macOS purpose string KO: "얼굴 위치를 찾아 마스크를 씌우는 데 카메라를 사용합니다. 영상은 이 Mac 밖으로 나가지 않습니다." / EN: "Garim uses the camera to find your face and draw a mask over it. Video never leaves this Mac."
- When a covered frame exists the strip moves on by itself. Colours and modes stay in the Look panel, off the path.

**Step 2, install.** Absent on Linux/PipeWire, and on Windows if the installer registered the driver.
- macOS KO: "시스템 설정에서 Garim Camera 스위치를 켜면 설치됩니다. macOS가 '차단됨'이라고 알려도 정상입니다." [시스템 설정 열기]
- macOS EN: "Turn on the Garim Camera switch in System Settings to install it. macOS may say it was “blocked”; that is expected." [Open System Settings]
- macOS, after the click, KO: "{경로}에서 Garim Camera를 켜세요. 기다리는 중…" / EN: "Turn on Garim Camera in {path}. Waiting…"
  - macOS 15: "일반 › 로그인 항목 및 확장 프로그램 › 카메라 확장 프로그램 ⓘ" / "General › Login Items & Extensions › Camera Extensions ⓘ"
  - macOS 13–14: "개인정보 보호 및 보안 › 보안 › 허용" / "Privacy & Security › Security › Allow"
  - macOS 26: Privacy & Security › Extensions, per the report (unsure; copy the Korean strings from the real OS)
- Windows KO: "Garim Camera를 설치합니다. Windows가 허용할지 물으면 '예'를 누르세요." [설치] / EN: "Install Garim Camera. When Windows asks for permission, choose Yes." [Install]
- On success, silently: self-test, register the login item, bring Garim to the front.

**Step 3, select.** No primary button; the action is in another app.
- KO: "회의 앱의 카메라 목록에서 Garim Camera를 고르세요." / EN: "Choose Garim Camera in your meeting app's camera list."
- Live line KO: "아직 Garim Camera를 쓰는 앱이 없습니다" / EN: "No app is using Garim Camera yet"
- Link KO: "어디서 고르나요?" / EN: "Where is the camera list?"; dismiss KO: [닫기] / EN: [Close]
- On detection (3 s debounce, not narrated) KO: "Zoom이 Garim Camera를 사용 중입니다. 설정이 끝났습니다." / EN: "Zoom is using Garim Camera. Setup is done." App unknown: "앱이 Garim Camera를 사용 중입니다. 설정이 끝났습니다." / "An app is using Garim Camera. Setup is done."

**Just-in-time, and exactly when**

| Item | Appears when |
| --- | --- |
| Version-specific macOS path | after [시스템 설정 열기] is clicked |
| "Not turned on yet" help | Garim regains focus with the request still pending (or 90 s pending) |
| "Quit and reopen the meeting app" | 30 s after step 2 succeeds with no app connected, or when "어디서 고르나요?" is opened |
| Per-app camera-list locations (Zoom, Meet, Teams, Webex, Discord) | only inside "어디서 고르나요?"; preselected when the app name is known; paths must be checked against current app versions (unsure) |
| Camera dropdown | only when more than one usable camera exists, in the Look panel; IR and virtual cameras excluded |
| Face-not-found hint | no face for 3 s in a live preview |
| Tray line (reuses the notice-card component, shown once) | first window close after step 2. KO: "가림은 트레이에서 대기하다가 회의 앱이 Garim Camera를 쓰면 켜집니다. 로그인할 때 자동으로 시작합니다." EN: "Garim waits in the tray and wakes when a meeting app uses Garim Camera. It starts when you log in." GNOME without tray: "가림은 백그라운드에서 대기합니다. 다시 열려면 앱 목록에서 가림을 실행하세요." / "Garim keeps running in the background. Open it again from the app list." |
| v4l2loopback path | Linux only, from failure 2's Linux variant |
| macOS notification permission | never in first run; a Settings › 알림 switch triggers the OS prompt |
| Exam-software note, tray-overflow tip | Help only |

**Deleted outright:** Welcome screen; step counter; three-prompts preview; "약 5분"; account/internet sentences (About and README); scope paragraph; camera-pick step; "아직 회의 앱에 적용되지 않았습니다" banner (the strip replaces it); "macOS 15 기준 안내"; every "나중에 하기" and its consequence note (closing the window is "later"); self-test success display; notification prompt; app chips; "3초 이상 … 1분이 지나면 …"; "앱마다 한 번씩 확인하세요"; "급할 때는 비디오 중지"; Done/preferences screen; "아이콘을 항상 보이게 하기"; the Windows elevation preflight.

Reading load: 5 sentences and about 40 words on the success path, against about 40 sentences and 320 words in A.

Spec changes this implies (ADR-0004 was the last such decision; these need the owner's call): §5.3 replaced; §4 precedence gets a "normal camera in use and not installed" variant; login item registered at install success; possibly installer-time driver registration on Windows.

## 5. Five most likely first-run failures and their inline help

1. **macOS: Garim Camera not approved** (user returned without turning the switch on, or could not find it). The button re-submits the request and opens the pane.
   - KO: "Garim Camera가 아직 켜지지 않았습니다. {경로}에서 스위치를 켜 주세요." [시스템 설정 다시 열기]
   - EN: "Garim Camera is not turned on yet. Turn on its switch in {path}." [Open System Settings again]
   - If the OS reports a policy block (unsure that a distinct error is exposed): "이 Mac은 관리자가 확장 프로그램 설치를 막아 두었습니다." [관리자에게 보낼 안내문 복사] / "This Mac's administrator blocks installing extensions." [Copy a note for the administrator]

2. **The meeting app is not on Garim Camera** (not in the list, or another camera chosen).
   - Not in the list. KO: "목록에 Garim Camera가 없으면 회의 앱을 완전히 종료한 뒤 다시 여세요." [앱별 위치 보기] / EN: "If Garim Camera is not in the list, quit the meeting app completely and open it again." [Show where to find it]
   - Another camera in use. KO: "Zoom이 다른 카메라를 쓰고 있습니다. Zoom의 카메라 목록에서 Garim Camera로 바꾸세요." [바꾸는 방법] / EN: "Zoom is using a different camera. Switch to Garim Camera in Zoom's camera list." [Show how]
   - Same, before install (fixes defect 1). KO: "Zoom이 일반 카메라를 쓰고 있습니다. Garim Camera 설치가 아직 끝나지 않았습니다." [설치 계속하기] / EN: "Zoom is using the normal camera. Garim Camera is not installed yet." [Continue setup]
   - Linux. KO: "Zoom과 Chrome은 추가 설치가 있어야 Garim Camera가 보입니다. Firefox에서는 지금 바로 됩니다." [추가 설치 안내] / EN: "Zoom and Chrome need one more install before they can see Garim Camera. Firefox works now." [Show install steps]

3. **Camera denied or cannot open.**
   - Denied (macOS privacy list, Windows global switch). KO: "카메라 권한이 꺼져 있습니다. 설정에서 가림의 카메라 사용을 켜 주세요." [카메라 설정 열기] / EN: "Camera access is off. Allow Garim to use the camera in Settings." [Open camera settings]
   - Busy or unplugged (spec §5.8). KO: "카메라를 열 수 없습니다. 다른 앱이 사용 중이거나 연결이 끊겼습니다." [카메라 선택] / EN: "Can't open the camera. Another app may be using it, or it is disconnected." [Choose camera]

4. **Face not found in the first preview** (dark room, backlight, lens cover, wrong camera).
   - KO: "얼굴을 찾는 중입니다. 화면을 정면으로 보고 얼굴 쪽을 밝게 해 주세요." [카메라 선택] (button only when more than one camera) / EN: "Looking for your face. Face the screen and light your face." [Choose camera]
   - Black image (spec §5.8). KO: "카메라 화면이 검게 나옵니다. 덮개나 카메라 끄기 키를 확인하세요." / EN: "The camera picture is black. Check the lens cover or the camera-off key."

5. **Windows: install refused** (UAC cancelled, or no administrator).
   - Cancelled. KO: "설치가 취소되었습니다. Windows가 물을 때 '예'를 눌러야 설치됩니다." [다시 설치] / EN: "Installation was cancelled. Choose Yes when Windows asks." [Install again]
   - No admin (second cancel, or elevation denied by policy). KO: "이 PC에서는 관리자만 설치할 수 있습니다." [관리자에게 보낼 안내문 복사] / EN: "Only an administrator can install this on this PC." [Copy a note for the administrator]

## Claims marked (unsure), to verify on real machines before the copy is frozen

- Exact wording and presence of the macOS "system extension blocked" alert on 15 and 26; the macOS 26 settings path; whether a deep link can open the exact pane.
- Whether macOS announces the login item, and its wording.
- Whether Garim can activate itself after approval on macOS 14+; an always-on-top compact window during the wait is the fallback to prototype.
- Which meeting apps need a restart to list a newly installed camera, per OS.
- Notice card above full-screen apps on macOS via egui/winit; always-on-top and positioning on Wayland compositors other than GNOME.
- egui/AccessKit live-region support, especially on Linux.
- Whether the Windows build is code-signed, and whether an installer exists.
- Current camera-list locations in Zoom, Meet, Teams, Webex and Discord.
