# Exceptional situations for capture and virtual camera: what others measure, and one hands-on session

Research for Garim spike S3's remaining part (unplug, sleep, wake) and the
"not measured" items of S1 part 2. Date: 2026-11-30. Read-only research:
no camera was opened, no VM started, no repository file changed.

Legend used throughout:

- **[V]** verified in the primary source cited (file and lines at the commit
  named, an issue, a man page or SDK header on this Mac, or a vendor page).
- **[I]** my inference from reading that source's code; the behaviour itself
  was not run.
- **[P]** my proposal; nobody else's practice.
- "Not found" lists the searches tried.

Source revisions read: OBS Studio `obsproject/obs-studio@6b658101`; Chromium
`chromium/chromium@f7039551` (GitHub mirror); libwebrtc
`webrtc.googlesource.com/src@1bf10d5d`; FFmpeg `FFmpeg/FFmpeg@1d375326`; Linux
`torvalds/linux@fe6ff8d5`; PipeWire `pipewire/pipewire@1ea436cf`; WPT
`web-platform-tests/wpt@1bd54868`; uhubctl `mvp/uhubctl@5387b2f1`; Apple
headers from the macOS SDK in `/Applications/Xcode.app` on this Mac (macOS
26.6.2, build 25G83); man pages on this Mac.

---

## 0. Facts about this Mac that change the plan [V, read on 2026-11-30 13:50 KST]

- `sysctl hw.model` = `MacBookAir10,1`: a notebook with a lid, so lid close,
  system sleep and display sleep are three different paths (section 1).
- `pmset -g assertions`: `PreventUserIdleSystemSleep` held by `caffeinate`,
  `Amphetamine`, `TeamViewer` ("TeamViewer session is active"), `backupd`,
  `coreaudiod`. Apple's header says this assertion blocks only idle sleep:
  "The system may still sleep for lid close, Apple menu, low battery, or other
  sleep reasons" and it "has no effect if the system is in Dark Wake"
  (`IOKit/pwr_mgt/IOPMLib.h` L275-289). So `pmset sleepnow` should still sleep
  the machine [I: the header names the Apple menu, not `pmset`]. A remote
  session (TeamViewer) drops when the Mac sleeps; if the maintainer drives the
  Mac through it, the wake plan must not depend on it.
- `system_profiler SPUSBHostDataType`: no USB video device was attached at
  13:50; the hubs present are Genesys Logic `05e3:0610`, `05e3:0626`,
  `05e3:0618`, `05e3:0608` and VIA `2109:0812`, `2109:2812`. `uhubctl` is not
  installed. VMware Fusion is installed with `vmrun` 1.17.0 and `vmcli`.
- Only one user account with UID >= 500 (`dscl`), so fast user switching
  cannot be tried without creating a second account.
- `/System/Library/CoreServices/Menu Extras/User.menu/.../CGSession` does not
  exist on this macOS, so the old scripted "lock screen / switch user" route
  is gone.

---

## 1. The situations

Columns: who documents or tests it; what breaks in practice; how it can be
triggered on macOS and what a software trigger does **not** reproduce.

| # | Situation | Documented or tested by | What breaks in practice | Trigger on this Mac |
| --- | --- | --- | --- | --- |
| 1 | **USB webcam unplugged while streaming** | Apple: `AVCaptureDeviceWasDisconnectedNotification`, "Posted when a device becomes unavailable" (`AVCaptureDevice.h` L33-41); `AVErrorDeviceWasDisconnected = -11808` (`AVError.h` L41). OBS stops the session and removes the input on that notification (`plugins/mac-avcapture/OBSAVCapture.m` L52-57, L1185-1218); its non-fast path then outputs a NULL frame, which clears the source (L321-352, L349). Chromium's device monitor turns it into a device-list change (`media/device_monitors/device_monitor_mac.mm` L205-232) and the manager into `kVideoCaptureManagerDeviceConnectionLost` (`content/browser/renderer_host/media/video_capture_manager.cc` L439-447). W3C: "a video track ... ends when the user unplugs the USB web camera" (mediacapture-main, MediaStreamTrack `ended`). Linux: every ioctl on a removed node returns `-ENODEV` (`drivers/media/v4l2-core/v4l2-dev.c` L359-371); UVC refuses new buffers with `-ENODEV` after disconnect (`drivers/media/usb/uvc/uvc_queue.c` L120-121, L290-304); a waiting `VIDIOC_DQBUF` returns `-EIO` once the queue is in error (`videobuf2-core.c` L2006-2008). | ffmpeg's avfoundation input registers no disconnect or runtime-error observer (only a transport-controls KVO, `libavdevice/avfoundation.m` L195-201) and waits for a frame with an untimed `pthread_cond_wait` (L1515-1532) [I: a read after unplug never returns]. libwebrtc's Linux capturer logs a failed `DQBUF` and returns `true`, so its loop keeps running and the error is never reported upward (`modules/video_capture/linux/video_capture_v4l2.cc` L420-466) [I]. nokhwa's macOS backend "blocks forever when frames stop" (Garim ADR-0008, already recorded). | Physical unplug. Software stand-ins: (a) `uhubctl -a off` on the hub port, if the hub is supported; uhubctl's README warns "not many USB hubs correctly support per-port power switching", and a hub that only cuts data "would still work to cut off USB data connection, but it cannot turn off power" (README L12-14, L336-341); on USB 3 hubs both the USB 2 and USB 3 halves must be switched (L154-160); macOS 26 needs libusb 1.0.30 or later (L172-173). Does not reproduce: contact bounce, the camera losing power and cold-booting its firmware (when only data is cut), the cable's own electrical events. (b) Handing the webcam to a running VMware guest removes it from macOS; `vmrun connectNamedDevice`/`disconnectNamedDevice` exist (`vmrun` help, 1.17.0), but no documented USB device name syntax was found (a VMware community thread asks for exactly that and has no answer: communities.vmware.com/t5/VMware-code-Discussions/VMRUN/td-p/2834833). Does not reproduce: power loss; it also needs a VM running. |
| 2 | **Unplugged while idle** (no reader) | Chromium and OBS refresh their device lists on the same notifications (rows above). | Mainly a stale device list: Garim's device choice must not point at a gone device on the next open. | Same triggers as 1. Can be folded into 1: while the camera is out, start a reader (opens a missing device) [P]. |
| 3 | **Replug and resume** | OBS reopens when the reconnected device's unique ID equals the saved one (`OBSAVCapture.m` L1141-1183); OBS Linux does the same from udev `add` (`plugins/linux-v4l2/v4l2-input.c` L735-751) and stops on `remove` "so we don't block the device node" (L752-776). | OBS #8471 (macOS 12, OBS 29.0.2): with the virtual camera running, cutting a webcam's power with a switchable hub port does not crash, but **powering it back on crashes OBS**, "multiple times per day" (github.com/obsproject/obs-studio/issues/8471). | Physical replug, or `uhubctl -a on`. The #8471 reporter's own setup is a per-port power switch, so a switchable hub is a faithful stand-in for this case [I]. |
| 4 | **A second camera plugged in, or a device-list change** | W3C `devicechange` on `MediaDevices` (mediacapture-main, "devicechange" event; the UA "MAY combine firing multiple events into firing one"). Chromium posts it from the connect/disconnect notifications (row 1). | The selected device must not change by itself; Garim's normal-camera monitor (ADR-0012 rule 4) must see the new device. | The replug in row 3 is a "device appears" event for the monitor and for the browser [P: chain them]. |
| 5 | **Another application takes or reconfigures the camera** | Apple: devices are shared; "Holding the device lock unnecessarily may degrade capture quality in other applications sharing the device" (`AVCaptureDevice.h` L276); `activeFormat` can change automatically and is KVO-observable (L356-367); `isInUseByAnotherApplication` is KVO-observable (L318-323); `wasInterruptedNotification` exists on macOS 10.14+, "for example ... another application taking control of needed hardware resources" (`AVCaptureSession.h` L59-68), but the interruption *reason* enum and `interrupted` property are not available on macOS (L71ff; L491-498 `API_UNAVAILABLE(macos)`). CMIO has exclusive "hog mode" holding a pid (`CMIOHardwareDevice.h` L403-405). Windows: Chromium treats `MF_E_HW_MFT_FAILED_START_STREAMING` as "may indicate that the camera is in use by another application" and asks the sensor activity monitor, defaulting after 500 ms (`media/capture/video/win/video_capture_device_mf_win.cc` L2612-2647, L2801-2825); Microsoft: a platform camera "can stream content to only one application at a time" (learn.microsoft.com/windows-hardware/design/device-experiences/camera-power-management). | The format under Garim changes mid-stream (size or pixel format of the buffer). | Software: open the same camera in a second process at another size, e.g. ffmpeg's avfoundation input to a null sink, as S3 already did for its baseline [P]. Does not reproduce: a meeting app's own configuration logic. |
| 6 | **Camera permission revoked while running** | W3C: `ended` fires when "the user revoked the permissions" (mediacapture-main, event table); WPT tests it only manually: `mediacapture-streams/MediaStreamTrack-end-manual.https.html` ("accept to share ... and then revoke that permission"). `AVErrorApplicationIsNotAuthorizedToUseDevice = -11852` (`AVError.h` L90). | Not found: what a running macOS process's open `AVCaptureSession` does when its TCC grant is removed (searched "tccutil reset Camera running app", Apple forums, eclecticlight.co). | `tccutil reset Camera <bundle id>` (man tccutil: "causing apps to prompt again the next time they access the service"). Does not reproduce: the System Settings toggle path, if it differs. Which bundle ID holds the grant for a process started from a terminal is not verified. Re-granting needs a click on the prompt. |
| 7a | **System sleep** (`pmset sleepnow`, Apple menu) | Apple: `NSWorkspace.willSleepNotification`, an observer "can delay sleep for up to 30 seconds"; `didWakeNotification` (developer.apple.com/documentation/appkit/nsworkspace/willsleepnotification, .../didwakenotification). IOKit: `kIOMessageSystemWillSleep` must be acknowledged or sleep continues "after a 30 second timeout"; `kIOMessageSystemHasPoweredOn` comes "1-5 or more seconds after initiating system wakeup"; at `kIOMessageSystemWillPowerOn` "most hardware" is not yet powered (`IOPMLib.h` L127-178; `IOMessage.h` L130-175). CMIO marks buffers with `kCMIOSampleBufferDiscontinuityFlag_SleepWakeCycle` ("received during a sleep/wake cycle") and has `kCMIOSampleBufferNoDataEvent_SleepWakeCycle` (`CMIOSampleBuffer.h`, discontinuity flags (1<<16) and no-data events = 5). | Chromium's AVFoundation capturer has no sleep handling (no `sleep`/`wake`/`suspend` match in `video_capture_device_avfoundation.mm`); it relies on a stall check: one check per second, five failures restart capture (L1015-1069), and on macOS 14 and later the restart is off by default, "See https://crbug.com/335210401" (L92-100). Garim's own note: no virtual-camera project was found that handles wake explicitly (`research_notes/.../virtual_camera_lifecycle.md` section 5). | `pmset sleepnow` (man pmset: "causes an immediate system sleep"). Does not reproduce: lid close (7b), and whatever else Apple menu sleep does differently (not found). |
| 7b | **Lid close** | Apple: `isSuspended` is YES "for the internal iSight on a notebook when the notebook's display is closed", KVO-observable (`AVCaptureDevice.h` L325-333). Chromium observes `suspended` and `connected` on every device (`device_monitor_mac.mm` L284-291, L319-330). Firefox bug 1629984: a suspended built-in camera was listed first and sites "sent a black image"; fixed in Firefox 78 by not enumerating suspended cameras; QA noted it still appeared when "third-party lid-sleep prevention software" was used (bugzilla.mozilla.org/show_bug.cgi?id=1629984). W3C lists "closing a laptop lid with an embedded camera" as a reason to mute (mediacapture-main, MediaStreamTrack muted). | With lid-sleep prevention (Amphetamine runs here) the lid can close without sleep: the built-in camera is suspended while the system is awake [I]. A DarkWake differs by lid state: a forum test found that with the lid open the scheduled job runs and "may still get suspended until a full wake"; with it closed it "does not run in any way until the lid is opened" (developer.apple.com/forums/thread/815034; a user's test, not Apple documentation). | Physical only. No software trigger for the lid was found. |
| 7c | **Display sleep only / screen lock** | Apple: `screensDidSleepNotification` (developer.apple.com/documentation/appkit/nsworkspace/screensdidsleepnotification). Chromium, on all desktop systems, starts a 15 s timer when the screen locks and then releases every camera session (`video_capture_manager.cc` L1049-1069; `video_capture_manager.h` L398-400: "Idle timeout value chosen based on UMA metrics"), and restarts them on unlock (L1090-1102). | A locked screen longer than 15 s makes Chrome close Garim Camera, so Garim's reader count goes to zero and its 30 s quit timer starts (ADR-0012 rule 2) [I]. Every real sleep with a password on wake includes this. | `pmset displaysleepnow` (man pmset). Locks only if the user's "require password" setting does; unlocking needs the person (password or Touch ID). |
| 8 | **Wake with the camera gone** (unplugged during sleep) | Not found as a test anywhere (searched OBS, Chromium, WPT, Apple forums for "wake" with "disconnect"). Apple's `kIOMessageSystemWillPowerOn` note above is the only related statement. | Unknown. | Chain: unplug (row 1), then `pmset sleepnow` with a scheduled wake, then wake [P]. |
| 9 | **Fast user switching** | Apple: `sessionDidResignActiveNotification` "allows an app to disable some processing" (developer.apple.com/documentation/appkit/nsworkspace/sessiondidresignactivenotification). | Not found for cameras. | Needs a second account (none exists). Proposed out of this session. |
| 10 | **Host process killed** | Measured by Garim in S1 part 2: `kill -9` of the feeder, placeholder after 349 ms; stalled feeder about 300 ms; restart shown within 160 ms (roadmap section 9). | Covered. | `kill -9`, `killall`. Fully software. |
| 11 | **Camera extension replaced or upgraded while streaming** | Apple forums: after upgrading a CMIO camera extension, `systemextensionsctl` showed "[activated enabled]" but "no daemon process ... is running. I need to reboot", Sonoma 14.5, again on 26.3.1; DTS asked for a bug report (developer.apple.com/forums/thread/756234). | Extension not running until reboot. | Needs the System Settings approval click (S1 part 2: "Replacing ... asked for approval in System Settings again"), so a hand. Proposed outside this session unless B1 needs it now. |
| 12 | **USB hub power loss** | OBS #8471's setup (row 3). | Same as unplug and replug, for every device on the hub at once. | `uhubctl` on the hub's upstream port if supported; otherwise pulling the hub. |
| 13 | **Format change mid-stream** | Row 5 (another app); CMIO `kCMIOSampleBufferDiscontinuityFlag_DataFormatChanged` (`CMIOSampleBuffer.h`). Chromium's AVFoundation capturer reports a configuration change to its receiver (`video_capture_device_avfoundation.mm` L1288-1293). | Size/format seen in the buffer differs from what was requested. | Row 5's second process. |
| 14 | **Memory pressure** | `memory_pressure -S -l warn|critical` simulates the system level "for <sleep_seconds>" (man memory_pressure). | Not found for cameras. | Software. Does not reproduce real allocation failure (with `-S`). |
| 15 | **Thermal pressure** | `pmset -g therm` / `thermlog` read thermal notifications (man pmset L89-91); currently "No thermal warning level has been recorded". | Not found for cameras. | No software trigger found; read-only observation only. |
| 16 | **Stall without error** (frames stop, device still present) | Chromium's stall check (row 7a); OBS Linux: `select` timeout of 5 frame periods by default, then `VIDIOC_LOG_STATUS` and an optional "auto reset" (`v4l2-input.c` L179-186, L203-231, L305, L812-814); libwebrtc Linux: 1 s `select` timeout (`video_capture_v4l2.cc` L429-431). OBS #9434 "Reload frozen webcams" (a request; frozen webcams on all systems). | Frozen picture. | Software: `kill -STOP` on the capturing process or a wedge in the test tool [P]. |
| 17 | **Linux and Windows only** (not in this Mac session) | Linux UVC sets `supports_autosuspend = 1` (`uvc_driver.c` L3330); PipeWire logs and drops the source on `SPA_IO_ERR` (`spa/plugins/v4l2/v4l2-utils.c` L1545-1550). Windows: `MEVideoCaptureDeviceRemoved` "Sent by the IMFMediaSource ... to indicate that the device has been removed" (learn.microsoft.com/windows/win32/medfound/mevideocapturedeviceremoved); `WM_DEVICECHANGE` with the symbolic link (learn.microsoft.com/windows/win32/medfound/handling-video-device-loss); `MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED 0xC00D3EA2`, `..._PREEMPTED 0xC00D3EA3`, `MF_E_HW_MFT_FAILED_START_STREAMING 0xC00D3704` (mingw-w64 `mferror.h` L95, L136-137). Modern Standby: "Windows automatically suspends foreground applications when the user presses the power button"; power-removed to first frame under 200 ms (camera-power-management page). | | In the guests: `echo 0 > /sys/bus/usb/devices/<port>/authorized` on Linux, VMware disconnect on both [P, unverified for this setup]. |

---

## 2. Indicators worth measuring

Each line: the indicator, where a precedent or threshold comes from, and
whether Garim already sets a number.

### Capture side (host)

| Indicator | Precedent or threshold | Garim's own number |
| --- | --- | --- |
| Time from the physical event to the error surfacing in the capture API (notification, error return, or timeout) | Chromium: no-frame stall = 5 checks at 1 s (`video_capture_device_avfoundation.mm` L1015-1069); OBS Linux: 5 frame periods (`v4l2-input.c` L183-184); libwebrtc Linux: 1 s `select` (L429-431); Chromium Windows: 500 ms default for the in-use report (`mf_win.cc` L2638-2645) | ADR-0013: an error when no frame arrives within the trait's timeout; the value is left to A6 |
| Time from the event to the output showing the neutral frame | none published | ADR-0011: a frame older than 333 ms is never shown, the placeholder after that; ADR-0012 rule 5 / invariant 1: neutral on error and after wake |
| Any output frame older than the staleness limit | Chromium mutes a track after 25 frame intervals without a frame, 100 for the first (`video_track_adapter.cc` L55-59, L1224-1240) | 333 ms (ADR-0011) |
| Any raw (uncovered) frame between the event and the neutral frame | Garim's own invariant; no external precedent | zero, by invariant 1 |
| Process alive; any call that does not return; exit code; panic or abort | S3 runner: a run over 60 s is killed and counts as "a call that does not return" (`scripts/run_spike_s3.sh` header); OBS #8471 crash on replug | ADR-0008: abort or a call that does not return is a failure |
| Device released, read from a second process | GNOME indicator off after 500 ms (roadmap section 7) | within 1 s (ADR-0008, roadmap phase 3), after stop, unplug, sleep and wake |
| Time from replug to the first new frame | Microsoft: power-removed to first frame under 200 ms, back to active within 100 ms (camera-power-management page; a driver requirement, not an app one) | none yet; record it |
| Time from wake to the first new frame, and to the first processed frame | IOKit: `HasPoweredOn` "1-5 or more seconds" after wake starts (`IOPMLib.h` L144-147) | ADR-0012: neutral until the first frame processed after wake |
| Whether the same device is reopened (unique ID kept) and the requested format granted again | OBS matches by unique ID (`OBSAVCapture.m` L1154-1156) | ADR-0013: format from one device format, read from the buffer |
| Number of connect/disconnect notifications around wake (does the USB webcam re-enumerate on wake?) | not found | record it |
| `isSuspended` and `isInUseByAnotherApplication` transitions | `AVCaptureDevice.h` L318-333; S3 found `isInUseByAnotherApplication` never changed for its probe | record both, plus CMIO `DeviceIsRunningSomewhere` and `DeviceIsAlive` (`CMIOHardwareDevice.h` L390-399) |
| `CaptureGeneration` increments on unplug, replug, format change, wake | roadmap section 9, A6 note | one increment per event |
| Memory, threads, open files across N cycles | OBS #8471 crashes after repeated cycles; Chromium caps D3D restarts (`mf_win.cc` L2649-2660) | none yet; [P] `footprint`/`vmmap --summary`, `lsof -p <pid> | wc -l`, thread count, at cycles 0, 1, N |
| Crash reports and core files | S3 runner lists them before and after | none may contain a frame (ADR-0008) |
| Order and timing of sleep notifications | `NSWorkspace` will/did, IOKit WillSleep/HasPoweredOn (above); `pmset -g log` "displays a history of sleeps, wakes" (man pmset L104) | ADR-0012 rule 5: stop capture and inference on sleep |

### Virtual camera side (extension and reading application)

| Indicator | Precedent or threshold | Garim's own number |
| --- | --- | --- |
| Extension sends only the placeholder from sleep until fresh host frames arrive; queued frames dropped after wake | Apple's sleep/wake discontinuity flag (`CMIOSampleBuffer.h`) | ADR-0011: queue drained after sleep; age on a clock that counts sleep |
| Reader-count property correct after wake (not stuck at the pre-sleep value) | lensbar's 5 s backstop poll (ADR-0011) | 5 s backstop |
| What the page sees: `track.readyState` (`ended`), `muted`/`unmute` events, `devicechange`, frame timestamps (stall), black vs placeholder | W3C mediacapture-main event table; Chromium mutes after 25 intervals; Chromium start timeout 10 s (`video_capture_impl.h` L134) | none; [P] the S1 page plus event logging |
| Whether Chrome released Garim Camera on lock and reopened it on unlock | Chromium 15 s lock timer (`video_capture_manager.h` L398-400) | ADR-0012: host quits 30 s after last reader |
| Reading application crashed or froze | OBS #7528 / Firefox bug 1793538 (crashes in Firefox with OBS's virtual camera module loaded); Apple forum 761771 (QuickTime stops consuming an extension's samples after a while) | record it |
| Chromium's own metrics names, for comparison wording | `Media.VideoCapture.DelayUntilFirstFrame`, `StartOutcome` (started / timed out / failed), `StartErrorCode{ApiType}`, `Error`, `Track.FrameDrop.{StreamType}`, `CreateDeviceSuccessLatency`, `StartSourceSuccessLatency`, `Win.ErrorEvent` (`tools/metrics/histograms/metadata/media/histograms.xml` L8612-8840, L8995) | [P] the same four: time to first frame, start outcome, error code, dropped frames |

---

## 3. One session with as few physical actions as possible [P]

### What really needs a hand

1. **One unplug** of the USB webcam while it streams.
2. **One replug** while a reader is active (the #8471 crash case).
3. **One unlock** after the one real wake (if the account asks for a
   password on wake; this is the user's setting, not to be changed for a test).
4. **Optional: one lid close and open**, only if lid behaviour is wanted now
   (row 7b); no software trigger exists.

Everything else is software. If `uhubctl` controls the webcam's hub port,
items 1 and 2 also become software for every repeat; one physical pull is
still worth doing once, because a data-only cut keeps the camera powered.

### Before the session (no camera opened)

- `pmset -g log`, `pmset -g assertions`, crash-report listing: baseline.
- Optionally install `uhubctl` and list hubs (`sudo uhubctl`) to see whether
  the port the webcam will use is switchable; this installs software and needs
  sudo, so the maintainer decides.
- Build and arm an event logger that opens no camera: NSWorkspace sleep, wake,
  screen and session notifications; IOKit system power messages;
  AVCaptureDevice connect, disconnect, `isSuspended`,
  `isInUseByAnotherApplication`; CMIO `DeviceIsRunningSomewhere` and
  `DeviceIsAlive`; each with wall-clock and `mach_continuous_time` stamps.
  `scripts/camera_in_use.swift` already reads two of these.
- Arm the capture tool under test (section 4), the in-use probe as a second
  process, and the S1 browser page logging track and device events. The
  person is told one action at a time and acts on a prompt.
- Choose the sleep length: longer than 15 s (Chrome's lock timer) and than
  30 s (Garim's quit timer), for example `pmset relative wake 90`. Man pmset
  says a relative wake "cannot be cancelled and is inherently imprecise"
  (L209-212). Whether setting it needs root was not checked (pmset needs root
  "to modify any settings", L35).

### Order

| Step | Action | Who | What it measures |
| --- | --- | --- | --- |
| 1 | Built-in camera streaming through the tool; Chrome reading Garim Camera fed by the host; `pmset relative wake 90; pmset sleepnow` | software | 7a, 7c (lock), the extension across sleep (S1's open item), wake to first frame, release reading |
| 2 | Wake. A scheduled wake may be a DarkWake (forum thread 815034); `caffeinate -u` "turns the display on" (man caffeinate) and `IOPMAssertionDeclareUserActivity` "causes the display to power on" (`IOPMLib.h` L540-546), so a waiting script can try to promote it [I: not verified to turn a DarkWake into a full wake]; otherwise a key press | software, or one key | as step 1 |
| 3 | Unlock | **hand** (password or Touch ID) | Chrome's reopen after lock |
| 4 | Swap to the USB webcam, streaming, Chrome reading | software | baseline |
| 5 | **Unplug** on prompt | **hand** | row 1: time to error, to neutral, stale frames, raw frames, process alive, release, page events |
| 6 | With the camera out: start and stop a reader | software | row 2, opening a missing device |
| 7 | With the camera out: sleep and scheduled wake again | software (+ unlock) | row 8 |
| 8 | **Replug** on prompt while a reader is active | **hand** | rows 3, 4, 12 (re-open by unique ID, first new frame, crash) |
| 9 | Second process opens the webcam at another size; then `kill -9` of the host; `memory_pressure -S -l critical` | software | rows 5, 13, 10, 14 |
| 10 | N software sleep cycles (and N `uhubctl` cycles if available) | software | growth across cycles |
| 11 | Optional: lid close and open with the built-in camera streaming | **hand** | 7b |

Minimum: two hand actions on the webcam, plus one unlock per real wake.
Step 7 adds a second unlock; it can be dropped if unplug-during-sleep is
accepted as untested.

---

## 4. Decisions needed before the session

1. **Which capture code is under test.** nokhwa is the only code that exists.
   On this Mac it opens the USB webcam only at 160x90 and "blocks forever
   when frames stop" (ADR-0008; S3 Mac part), so an unplug on nokhwa is
   expected to end in "a call that does not return". That fails S3 on a
   defect already recorded. ADR-0013's Confirmation requires the new
   AVFoundation backend to be run through "unplugging, sleep and wake" on
   both cameras anyway. **Proposal [P]:** do not spend the hand actions on
   nokhwa. Hold the unplug and replug (steps 4 to 8) for the A6 backend.
   Either hold the whole session too, or now run only the hands-free sleep
   part (steps 1 to 3: the extension across sleep with a synthetic feeder,
   plus nokhwa on the built-in camera) and accept that the sleep step is
   repeated with A6.
2. Whether the extension's sleep check (S1 part 2's open item) joins the
   same sleep. It needs no capture code. Proposal: yes.
3. Whether to install `uhubctl` (sudo, libusb 1.0.30+ on macOS 26) and test
   the hub first. Which port the webcam uses.
4. How the maintainer drives the Mac during the session. A remote-control
   session (TeamViewer holds an assertion now) drops at sleep, so the wake
   and unlock steps must work without it.
5. Amphetamine's lid setting, if step 11 is wanted. Firefox QA saw
   lid-sleep prevention change camera enumeration.
6. Per ADR-0008 and engineering.md "Checks on a real camera": the
   maintainer's agreement in that session, no frame looked at or stored, the
   crash-report deviation restated as in S3.

---

## 5. Not found, with the searches tried

- A virtual-camera project that handles wake explicitly: Garim's earlier
  search (`virtual_camera_lifecycle.md` section 5), plus a GitHub issue
  search in obsproject/obs-studio ("virtual camera sleep", "camera wake
  sleep macOS") and webcamoid/akvirtualcamera ("sleep", "disconnect"). Only
  OBS #8471 is relevant.
- A v4l2loopback issue on suspend or resume: GitHub search in
  v4l2loopback/v4l2loopback ("suspend", "resume sleep"). None relevant.
- A WPT test for unplug or sleep: the `mediacapture-streams` directory
  listing. Only the manual permission-revocation test exists.
- A CMIO extension sleep/wake bug report: web search "CMIOExtension camera
  extension after sleep wake". Only upgrade (756234) and freeze (761771)
  threads, neither about sleep.
- Camo or NVIDIA Broadcast wake behaviour: web search. Nothing primary.
- What a running process's capture session does when TCC camera access is
  reset: web search plus Apple's resetting-access page. Not documented.
- The `vmrun` device name syntax for USB devices: web search. Unanswered
  community thread only.
- GStreamer v4l2src's unplug path: `gstv4l2bufferpool.c` was read
  (`gst_v4l2_buffer_pool_poll`, L1208-1240), but the error mapping lives in
  `gst_v4l2_object_poll`, which was not read.

## 6. Decided with the maintainer on 2026-11-30

- The hands-on session waits for the macOS capture backend of track A6.
- `uhubctl` 2.6.0 with libusb 1.0.30 on macOS 26.6.2, run without root,
  found no compatible hub: the hubs here are GenesysLogic `05e3:0626`,
  `05e3:0610`, `05e3:0618` and VIA Labs `2109:0812`, none of which reports
  per-port power switching. Unplug and replug are done by hand, once each;
  repeats use sleep cycles only. The tool was removed again.
- Sleep is tested only with the maintainer at the Mac: a forced sleep ends
  the remote-control session, and a scheduled wake that does not turn the
  display on would leave the Mac unreachable.
- No lid test.
