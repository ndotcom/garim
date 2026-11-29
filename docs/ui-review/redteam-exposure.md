# Red-team review: face-exposure and false-safety paths in `docs/ui-spec.md` (draft v1)

Scope: paths by which the user's real face reaches other people, or the user
wrongly believes they are covered, caused or enabled by the UI design.
Sources read: `docs/ui-spec.md`, `CLAUDE.md`, `.claude/rules/privacy-invariants.md`,
report sections 4, 5, 9. No code exists yet, so every finding is against the
spec. Where an OS or meeting-app behaviour is not something I could confirm
from the report, it is marked **(unsure)** and belongs in the app-matrix test.

Structural observation that drives most findings: Garim's fail-closed
guarantee covers only frames that pass through Garim Camera. The dominant
real-world failure is the meeting app not reading Garim Camera at all. For
that case the spec has exactly one defence (G4: detect and notify), it is
detection after exposure, and it is routed through the least reliable channels
available (OS notification, tray icon).

Severity: Critical = face exposed without the user knowing; High = exposed and
found out late, or false sense of safety. Likelihood: common / occasional / rare.

---

## Findings (most severe and likely first)

### 1. The preview caption "This is what others see" is false whenever the meeting app is not on Garim Camera
- **Scenario:** Student opens Garim before a lecture, sees the covered face under "상대방에게 이렇게 보입니다", closes the window, joins Zoom/Meet. The meeting app is on the built-in camera (never set, reset, other browser profile).
- **What goes wrong:** §4.3 shows Garim's own output regardless of whether any consumer exists; with no consumer it even starts a local session to produce it. The caption asserts something Garim cannot know. Others see the raw face; the user has just been told otherwise by the product.
- **Severity / likelihood:** Critical / common.
- **Spec edit:** §4.3 and §4.1: caption is state-dependent. With a consumer: "Zoom에 이렇게 보내는 중 / Sending this to Zoom". Without: "가림 카메라를 선택한 앱에만 이렇게 보입니다. 지금은 어떤 앱도 가림 카메라를 쓰고 있지 않습니다." If any other process is reading a physical camera, the preview is replaced by the Exposed banner (finding 3), not shown beside it. Remove the unconditional wording from G1 too.

### 2. The only exposure alert travels through OS notifications and the tray, both of which are suppressed during meetings
- **Scenario:** Employee on Windows 11 joins Teams full-screen, or is presenting (display duplicated), or has Do Not Disturb on; on macOS a Focus mode is on, or the screen is shared/mirrored, or Garim was never granted notification permission (the first-run guide has no step that requests it). Teams is on the physical camera.
- **What goes wrong:** Windows turns Do Not Disturb on automatically for full-screen apps and duplicated displays by default; macOS hides notifications while sharing/mirroring by default and delivers nothing if authorization was never granted. Windows 11 puts new tray icons in the hidden overflow; in full-screen the taskbar/menu bar is not visible at all; macOS menu-bar items can be hidden behind the notch. G4's "told within 2 s" is not met; the face is live for the whole call.
- **Severity / likelihood:** Critical / common.
- **Spec edit:** §4.5 row 1: channel becomes "Garim-owned always-on-top alert window on every display (not an OS notification) + sound + tray; OS notification additionally". Alert persists until the condition clears or the user dismisses it for this call. G2 gets the explicit exception "except the exposure alert". Add a first-run sub-step that requests notification permission and fires a test alert the user must confirm seeing; on Windows instruct pinning the tray icon. Primary action text becomes "지금 회의 앱에서 비디오를 끄세요" with the per-app shortcut, secondary "가림 카메라로 바꾸는 방법" (the current action teaches while the face is live, and meetings are recorded).

### 3. "Attention" merges setup nags with live exposure, training the user to ignore the badge
- **Scenario:** User skipped step 5 or never did the Discord tab; the tray has shown "확인 필요" with a badge for two weeks. Today Zoom opens the physical camera. Same icon, same label.
- **What goes wrong:** §3 lists "driver not approved, permission denied, wrong camera in use" as one state with one icon; §4.2 says unfinished steps also raise Attention. The one moment that matters is visually identical to a to-do list.
- **Severity / likelihood:** Critical / common.
- **Spec edit:** §3: add a separate state **Exposed / 노출 중** ("Zoom이 일반 카메라를 사용 중") with its own shape and the only use of the danger colour; it outranks every other state. Add a precedence line: Exposed > Attention > Full cover > Holding > Covering > Paused > Warming > Idle. Unfinished optional steps never raise Attention; they stay in the checklist strip.

### 4. macOS: wrong-camera detection is blind exactly while Garim is working, and cannot name the app
- **Scenario A:** User is covered in Zoom (Garim holds the built-in camera). They open a Meet tab for a second call, or use Zoom's "share content from 2nd camera", which picks the built-in camera. **Scenario B:** In Zoom they hit the switch-camera shortcut (Cmd+Shift+N / Alt+N) by accident; Zoom moves to the physical camera.
- **What goes wrong:** Per report §5, the macOS signal is `kCMIODevicePropertyDeviceIsRunningSomewhere` with no PID and known false positives. While Garim itself is capturing, the property is already true, so a second reader changes nothing (A). In B the consumer leaves Garim Camera, Garim enters cooldown (1–30 s per the report) still holding the camera, then shows neutral "Idle"; nothing ever says "exposed". The tray says "Covering · Zoom" (A) or "Idle" (B) while the face is live. Also the notification text "Zoom이 일반 카메라를…" cannot be produced on macOS without the fragile log-parsing path.
- **Severity / likelihood:** Critical / occasional.
- **Spec edit:** Add to §3/§4.5 a rule: "When the last consumer disconnects, Garim releases the physical camera immediately (cooldown keeps models warm, not the device) and re-checks; if any physical camera is still running, state = Exposed." While Covering on macOS, periodically (unsure what period is tolerable) or on any device-list/consumer change, do the same release-and-recheck behind a held frame. Define the macOS wording without an app name ("다른 앱이 일반 카메라를 사용 중입니다"). Change G4 to state per-OS guarantees honestly instead of a flat 2 s.

### 5. Garim Camera can cease to exist, and meeting apps then fall back to the physical camera silently
- **Scenario:** (Linux) the guide shows a `modprobe` command (§4.2 step 3); it is not persistent, so after every reboot the device is gone; the PipeWire node exists only while Garim runs. (macOS) a major OS upgrade leaves the system extension disabled or "activated waiting for user" (report §4 documents this on 26). (Windows) if the MF camera is created with session lifetime it vanishes when Garim exits (unsure which lifetime is planned). The user joins a call as usual.
- **What goes wrong:** The saved camera is missing, so Zoom/Teams/browsers pick the default or first camera, typically the built-in one (unsure per app; WebRTC apps that store a deviceId generally fall back to the default). No error is shown. The row "가림 카메라가 꺼져 있습니다" only fires if Garim is running and the notification is seen, and its wording ("turned off") hides the consequence.
- **Severity / likelihood:** Critical / common on Linux, occasional on macOS/Windows.
- **Spec edit:** New requirement in §4.2 step 3 and §4.4 Virtual camera: "Garim Camera must stay enumerable when Garim is not running and across reboots; when the host is absent the driver emits the substitute frame." Linux guide shows the persistent configuration (modules-load.d + modprobe.d options), not a one-off command. At every login and wake, Garim verifies the device exists; if not, state = Attention with text "가림 카메라가 없습니다. 회의 앱이 일반 카메라로 얼굴을 그대로 보낼 수 있습니다" and the alert window of finding 2 if any camera is in use.

### 6. "Garim is not running" has no representation, and it disables the only exposure detector
- **Scenario:** User clicks Quit in the popover (one click, next to Settings), or Garim crashes, or the user quit the first-run guide before step 5 so start-at-login was never registered, or the OS kills it under memory pressure. Next call uses the physical camera.
- **What goes wrong:** No tray icon looks identical to a hidden tray icon. §3 has no "not running" row. The monitor that implements G4 lives in the process that is gone. Nothing detects or reports anything.
- **Severity / likelihood:** Critical / occasional.
- **Spec edit:** §4.1: Quit shows a confirmation naming the consequence ("종료하면 잘못된 카메라 경고가 꺼집니다"), and is refused with an explanation while a consumer is connected (offer Pause/Cover everything). Start-at-login is registered when step 2 completes, not at step 5. Add a minimal watchdog/relaunch requirement (driver-triggered start on consumer connect, as the report's MF sample pattern does; login agent restart on crash) and a "restarted after a crash, you stayed covered / were not covered" message.

### 7. "Covering" means "at least one face is covered", not "your face is covered"
- **Scenario:** A sibling walks behind the user, or there is a poster/monitor face in frame. The user turns to profile or the light drops; their track is lost and expires while the other track stays alive. Or "Cover other faces too" is off and the larger/closer face is someone else leaning in.
- **What goes wrong:** Report §9-1 goes to full cover only when *all* tracks expire. With one surviving track the pipeline stays `Covered`, the tray shows the filled accent mask, and the user's own face is raw. With the toggle off, "which face is mine" can only be a size/centre heuristic (recognition is forbidden by invariant 2), so the cover can jump to the wrong person. Report §9-8 additionally proposes dropping face boxes outside the person mask (posters, monitors), which also drops a mirror reflection or a framed photo of the user.
- **Severity / likelihood:** Critical / occasional (common in shared rooms).
- **Spec edit:** §3: define Covering as "every tracked face covered and no track expired within the hold window while a person is still segmented in its last region; otherwise Full cover". Status line shows the count ("가림 중 · 얼굴 2"). §4.4: delete "Cover other faces too" from v1 (always on). Add a line that detections are never filtered out for covering purposes; out-of-person boxes get a blur cover instead of a 3D mask.

### 8. First run shows a covered face before any protection exists, and every step is skippable
- **Scenario:** Student installs five minutes before class. Step 2 shows the covered preview ("the first thing the user sees is a covered face"). The macOS approval pane in step 3 is confusing; they skip 3 and 4 and join.
- **What goes wrong:** The preview is the strongest possible signal of "it works". The virtual camera is not installed or not selected. The only counter-signal is a checklist strip in a window they closed and the overloaded Attention badge.
- **Severity / likelihood:** High / common.
- **Spec edit:** §4.2: until step 3 is verified and at least one app is verified in step 4, every preview carries a non-dismissable banner "아직 보호되지 않습니다. 회의 앱은 아직 일반 카메라를 사용합니다", and the tray state is a distinct "Not set up" (not Idle). Skipping step 3 or 4 requires acknowledging that sentence. Step 4 is not "complete" until a consumer connection is observed.

### 9. Camera choice is remembered per app, per browser profile and per site; step 4 verifies one app once
- **Scenario:** Zoom was set up. Next week the lecture is on Meet in Chrome, or in an incognito window, a second browser profile, after clearing site data, or in Webex/Discord for the first time. Many apps join with video on.
- **What goes wrong:** Each of those starts on the default camera. Detection (if it works, findings 2 and 4) arrives after the face was sent; reaction time is tens of seconds; the meeting may be recorded.
- **Severity / likelihood:** High / common.
- **Spec edit:** §4.2 step 4: add per-app "also set: turn off my video when joining" instruction and, for browsers, the browser-level default camera setting, not only the site picker. Main window gains a persistent "Apps" list: each app ever seen on a physical camera or on Garim Camera, with "verified on Garim Camera at <date>" or "last used your normal camera". Add a "Test this app" button that waits for a consumer connection.

### 10. Substitute frames look like a broken camera, so users "fix" it by selecting the physical camera
- **Scenario:** Garim crashed or was quit; the driver sends the textless grey shutter (§4.6). Or the detector cannot find the face (backlight) and the self-view is a blur for minutes; the only message is popover text nobody opens (§4.5 row 3). Or New Teams shows a frozen frame / Webex shows black (known OBS-driver issues, report §4). Or Windows lists two "Garim Camera" entries, DirectShow and MF (unsure), and one misbehaves.
- **What goes wrong:** The user opens the meeting app's camera menu and picks the camera that "works". This is a deliberate click, but made without understanding that it removes all cover.
- **Severity / likelihood:** High / common.
- **Spec edit:** §4.6: after N seconds (suggest 3) of host absence the driver frame shows an icon and one line ("가림이 실행 중이 아닙니다"), reversing the "no text" rule for this one frame. §4.5 row 3: Full cover over 5 s raises a visible, non-OS toast with "얼굴을 찾지 못했습니다, 화면 전체를 가리는 중. 카메라를 바꾸지 마세요." §4.2 step 4 note is strengthened to "다른 카메라를 선택하면 가림이 전혀 적용되지 않습니다". Require one identically named device per app view on Windows.

### 11. Repair, uninstall and update are available mid-call and remove the device
- **Scenario:** During a call the video stutters; the user opens Settings > Virtual camera > Repair, or clicks "업데이트" in the popover.
- **What goes wrong:** The device is unregistered/replaced. Meeting apps that lose the active camera may switch to another available one (unsure per app; test Zoom, Teams, Meet). That one is the physical camera.
- **Severity / likelihood:** High / occasional.
- **Spec edit:** §4.4/§4.5: Repair, Uninstall and Update are disabled while any consumer is connected or any physical camera is in use, with the reason shown. Uninstall ends with a screen stating that meeting apps will now show the real face. After update/repair, Garim verifies the device and reports the result.

### 12. Cover modes and margins have no strength floor
- **Scenario:** User picks Mosaic or Blur because the mask "looks weird", drags "mask size margin" (§4.3) or "cover margin" (§4.4; two controls for the same thing) to minimum, selects Battery saver.
- **What goes wrong:** Fine mosaic and light blur leave acquaintances able to recognise the face, and video gives many frames to integrate; published work shows obfuscated faces can be re-identified by trained models. An emoji sized to the box leaves hairline, ears and jaw. Battery saver implies inference skipping with mask reuse (report §9-15), so on a fast head turn the mask lags and a strip of face is exposed for 100–200 ms; one such frame in a recording is permanent. The tray still says "Covering".
- **Severity / likelihood:** High / occasional.
- **Spec edit:** §4.4 Cover: state floors in face-relative units (blur radius and mosaic cell as a fraction of face width; emoji and mask extent at least the full face oval plus margin; margin minimum > 0). Merge the two margin controls into one. Battery saver automatically raises the margin; say so in the UI. No mode is offered that fails the floor.

### 13. What "covered" covers is never defined; a KF94-style mask leaves the upper face visible
- **Scenario:** Default mode is 3D mask. Report §9-7 describes the asset as a surgical/KF94 mesh. Classmates see eyes, brows, forehead, hair.
- **What goes wrong:** If that is the shipped shape (unsure; the spec does not say), the label "가림 중 / Covering" and the welcome promise overstate it: people who know the user recognise them. The user believes they are unidentifiable.
- **Severity / likelihood:** High / common if the mask is half-face.
- **Spec edit:** §4.1/§4.3: each mode chip states its covered area; §4.2 step 2 adds one screen "여전히 보이는 것: 머리, 옷, 방, 목소리, 표시 이름" and, for a half-face mask, "눈과 이마". Either make the default a full-face cover or rename the half-face mode so it does not inherit the word "가림" unqualified.

### 14. Default full cover is a "heavily blurred scene"
- **Scenario:** The user leans close to read the screen; the face fills the frame and detection drops; state goes to Full cover. Or a pipeline error occurs.
- **What goes wrong:** A blur tuned for a room is weak relative to a face that fills the frame. Even at distance it leaks skin tone, hair, clothing, number of people, room layout and presence. "Pipeline error -> blurred scene" also assumes capture and blur still work during the error; if they do not, the frame is undefined in the spec.
- **Severity / likelihood:** High / occasional.
- **Spec edit:** §4.6: full cover caused by an error is always the solid/gradient frame. The blurred-scene variant is defined as a fixed tiny downscale (for example 16x9) upscaled smoothly, independent of face size. **DECISION** to add: make solid the default and blurred scene the option.

### 15. Idle and Paused are neutral, calm and mislabelled, yet "Idle during a call" is the most dangerous state
- **Scenario:** In a call the user glances at the tray: outline mask, "대기 중". They read it as "standing by, protecting me". Or they see "일시정지" and are unsure whether covering is paused (face shown) or video is paused.
- **What goes wrong:** Outline vs filled mask at 16 px, on a macOS template (monochrome) menu-bar icon (unsure whether colour is planned there), is not a glanceable difference. The wording reassures.
- **Severity / likelihood:** High / occasional.
- **Spec edit:** §3: Idle becomes "사용 안 함 · 어떤 앱도 가림 카메라를 쓰고 있지 않습니다 / Not in use"; Paused becomes "영상 멈춤 · 상대방에게 빈 화면이 보입니다". Idle uses an empty/hollow shape that shares no silhouette with Covering. Add to G6 a test: states distinguishable at 16 px in monochrome.

### 16. Hot-plug and multi-camera: the monitor is specified for "the physical camera"
- **Scenario:** User docks the laptop; an external webcam appears. Meet offers to switch to the newly connected camera (unsure of the exact prompt), or macOS Continuity Camera makes an iPhone the preferred camera for apps that follow system preference (unsure which meeting apps do). The user accepts, or the app switches.
- **What goes wrong:** Garim is configured for the built-in camera; a monitor scoped to that device does not see the external one.
- **Severity / likelihood:** Medium-High / occasional.
- **Spec edit:** §4.5 row 1 and G4: "any video capture device other than Garim Camera, including devices connected after start". On a device-arrival event during a call, re-run the check after 2 s.

### 17. The consuming app name in the status line can be wrong or unavailable
- **Scenario:** Popover shows "가림 중 · Chrome". The Chrome reader is a camera-test tab; the Meet tab is on the physical camera. Or on Linux, where v4l2loopback reports only 0/1 (report §5), or on the Windows MF path where the reader may be the FrameServer service rather than the app (unsure). Step 4's "Zoom is using Garim Camera" can also be triggered by a brief device probe.
- **What goes wrong:** A named app is read as "that call is covered".
- **Severity / likelihood:** Medium / occasional.
- **Spec edit:** §4.1: show an app name only when attribution is by PID from the driver; otherwise "앱 1개가 가림 카메라 사용 중". For browsers add "(탭은 확인할 수 없음)". Step 4 confirmation requires a stream sustained for 3 s or more.

### 18. Alert fatigue from non-meeting readers leads users to silence the one alert that matters
- **Scenario:** Photo Booth, OBS, a browser passport-photo page, Windows Hello's camera, the macOS false positives noted in report §5, or Garim's own local preview trigger "얼굴이 그대로 보입니다" repeatedly. The user disables Garim notifications in OS settings.
- **What goes wrong:** The spec says "meeting app" but defines no way to tell one; no per-app mute exists, so the only available mute is global.
- **Severity / likelihood:** Medium / common.
- **Spec edit:** §4.5: exclude Garim's own sessions; where a PID exists, offer "이 앱은 경고하지 않기" per app, listed and reversible in Settings; never offer a global off switch for the exposure alert; debounce short opens.

### 19. Global hotkeys are toggles on a state the user cannot see
- **Scenario:** User enables "toggle full cover" on a key combination that a game or IDE also uses. They set full cover and step away from a visible room; a later accidental press toggles it off. Same for Pause.
- **What goes wrong:** The face stays covered (fail-closed holds), but the scene, other people and anything the user meant to hide become visible without feedback.
- **Severity / likelihood:** Medium / occasional.
- **Spec edit:** §4.4 Shortcuts: hotkeys only move toward more cover (full cover on, pause on); returning requires the popover, or the same key held for 1 s, with an on-screen confirmation in either direction. Warn on registration conflicts.

### 20. Sleep/wake and shared computers
- **Scenario:** Laptop sleeps mid-call and wakes; or a family PC has two accounts and Garim was set up in one.
- **What goes wrong:** The invariants list startup, device switch and resolution change as Blackout triggers, not wake; the spec has no state for it. In the second account the virtual camera is installed system-wide but no Garim host or monitor runs there, and no onboarding happened; that user sees "Garim Camera" in Zoom and may assume it works, or uses the physical camera with no warning.
- **Severity / likelihood:** Medium / occasional.
- **Spec edit:** §3: wake and session switch enter Warming (shutter) until the first covered frame. §4.6: the host-absent driver frame (finding 10) covers the second-account case. Document that setup is per user.

### 21. Background "Off" plus identity in the scene
- **Scenario:** Face is covered; behind the user are a mirror, a dark window at night, a framed photo, a name badge on a lanyard, a diploma.
- **What goes wrong:** Identity is revealed without the face. Reflections and photos may or may not be detected as faces (and see finding 7 on filtering).
- **Severity / likelihood:** Medium / occasional.
- **Spec edit:** §4.2 step 2: offer background blur/image at the same moment as the first preview with one line explaining why; **DECISION** to add: default background mode Blur.

### 22. The user cannot verify the fail-closed promise
- **Scenario:** An anxious user wants to know what happens if tracking fails. Nothing in the UI lets them see it; G1 claims they "always know".
- **What goes wrong:** Trust is unverifiable, so users either over-trust (findings 1, 8) or abandon the tool mid-call (finding 10).
- **Severity / likelihood:** Medium / common.
- **Spec edit:** §4.2 step 2: add "손으로 카메라를 가려 보세요" and show the Full cover state live, with the sentence "얼굴을 못 찾으면 화면 전체를 가립니다. 얼굴이 그대로 나가는 경우는 없습니다."

### 23. "Hold time: Short / Normal / Long" does not say which direction is safer
- **Scenario:** User picks Short thinking it reduces lag, or Long thinking it is "more protection".
- **What goes wrong:** The setting is ambiguous: time before the cover is dropped (would violate invariant 1) or time before escalating to full cover. A reader of the spec cannot tell, so an implementer could build the unsafe meaning.
- **Severity / likelihood:** Medium / rare.
- **Spec edit:** §4.4: rename to "얼굴을 놓친 뒤 화면 전체를 가리기까지의 시간" and state that the cover is never removed when the timer ends.

### 24. Garim's own windows in a screen share, and the diagnostic log
- **Scenario:** User shares the whole screen with the main window open; or pastes "Copy diagnostic log" into a public issue.
- **What goes wrong:** The share shows only the covered output (acceptable), but the background image library may show personal photos, and the camera picker must never render raw thumbnails (unspecified). The log may contain meeting app names with timestamps, camera device names ("<name>'s iPhone Camera") and image paths containing the account name.
- **Severity / likelihood:** Low / occasional.
- **Spec edit:** §4.3: "No surface ever renders an uncovered frame, including camera picker thumbnails and step 2 before the model is loaded (show shutter)." §4.4 About: the log redacts device names, user paths and app names, and shows the text before copying.

---

## Spec vs invariants

- Invariant 1 is met for frames inside Garim Camera, but the spec's goals G1/G4 and the caption in §4.3 extend the claim to "what others see", which the invariant does not and cannot guarantee. The spec should state the boundary in one sentence in §3.
- §3 "Full cover: face lost or pipeline error" with a blurred-scene default depends on the failing pipeline (finding 14).
- §4.4 "Cover other faces too" (off) cannot be implemented correctly without knowing which face is the user's, which invariant 2 forbids (finding 7).
- "Hold time" needs wording that cannot be read as a timed un-cover (finding 23).
- §4.5's wrong-camera monitor must be specified as device-state observation only (no frames read from other devices); otherwise it invites an implementation that opens the physical camera to "check".

---

## Top 5 changes I would require before shipping

1. **A dedicated "Exposed" state with an alert Garim draws itself** (always-on-top window + sound, all displays), independent of OS notifications, outranking every other state, leading with "turn off your video now". Split it from Attention. (Findings 2, 3, 18)
2. **Never claim "this is what others see" without evidence.** Captions, banners and the first-run preview are driven by the consumer connection and the physical-camera monitor; "Not set up" and "Not in use" are explicit states. (Findings 1, 8, 15)
3. **Garim Camera never disappears and never looks broken.** Persistent device on all three OSes, self-explaining driver-side frame when the host is absent, watchdog/relaunch, start-at-login registered early, and Quit/Repair/Uninstall/Update blocked while a call is live. (Findings 5, 6, 10, 11)
4. **Close the macOS detection gap and define state precedence.** Release-and-recheck when the last consumer leaves and periodically while covering; honest per-OS guarantees in G4; monitor all capture devices including hot-plugged ones. (Findings 4, 16, 17)
5. **Per-face fail-closed and strength floors.** Covering means every tracked face; an expired track with a person still present forces full cover; remove "Cover other faces" off; floors for blur, mosaic, emoji and margin; solid full cover on errors; say plainly what each mode leaves visible. (Findings 7, 12, 13, 14)
