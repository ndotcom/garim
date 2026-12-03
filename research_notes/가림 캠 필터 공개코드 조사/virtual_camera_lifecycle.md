# Virtual camera lifecycle behaviour: precedents (2026-11-30)

Scope: the six behaviour requirements of `docs/ui-spec.md` section 10
(items 1 to 5 and 8) that ADR-0012 decides, and the macOS transport facts
ADR-0011 cites. Sources were read at the commits given. Licences: OBS
GPL-2.0, akvirtualcamera GPL-3.0, v4l2loopback GPL-2.0, OverSight GPL-3.0,
gaze GPL-3.0, Windows-Camera MIT, Hammerspoon MIT, CropCam MIT,
auto-launch MIT, Unity Capture MIT (filter) and zlib (plugin) by its
README; blink-cocoa has no recognised licence, and FastBG, lensbar have
none: from those only behaviour and numbers are taken.

## 1. Listed when the host is away; a "not running" picture

- OBS, macOS: the extension loads a placeholder image from its own bundle
  and a timer draws it while no sink client has started
  (`obsproject/obs-studio@6b658101861d`,
  `plugins/mac-virtualcam/src/camera-extension/OBSCameraDeviceSource.swift`
  L101-109, L141-189).
- OBS, Windows: the filter shows its built-in placeholder whenever the
  shared queue is not ready (`plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp`
  L179-192, L237, same commit); the filter is registered once and stays
  listed without OBS running.
- Unity Capture: the user chooses what "never started" and "sending
  stopped" show; a timeout in milliseconds decides when sending counts as
  stopped (<https://github.com/schellingb/UnityCapture>, README L104-124).
- v4l2loopback: loads at boot from `/etc/modules-load.d`, options in
  `/etc/modprobe.d`; `timeout` sends null frames when the producer stops
  and `v4l2loopback-ctl set-timeout-image` sends an image instead
  (<https://github.com/umlaeute/v4l2loopback/blob/480d12b1f4df/README.md>
  L233-248, L329-354).
- A Media Foundation virtual camera persists across sessions only with
  system lifetime
  (<https://learn.microsoft.com/en-us/windows/win32/api/mfvirtualcamera/nf-mfvirtualcamera-mfcreatevirtualcamera>).
- Disagreement: OBS, Unity Capture and akvirtualcamera keep the picture in
  the driver; v4l2loopback shows black unless an image is configured.

## 2. Starting the host when an application opens the camera

- akvirtualcamera launches its broker service from the bridge that the
  filter loads inside the reading process
  (`webcamoid/akvirtualcamera@9cf77ae6379e`,
  `windows/VCamIPC/src/ipcbridge.cpp` L741-753, L829-848). It starts a
  broker, not the producing application.
- Microsoft's virtual camera sample signals a tray application that is
  already running over a named pipe and does not launch it
  (<https://github.com/microsoft/Windows-Camera/blob/626f8b19c5f3/Samples/VirtualCamera/README.md>
  L17).
- Camo announced in July 2020 that it loads its application when the
  camera is opened (release notes cited in
  `camera_in_use_auto_activation.md`). That was before camera extensions
  existed (macOS 12.3): the driver was a DAL plug-in running inside the
  reading application, like the Windows filter, so it is a precedent for
  a driver that launches its host from the reader's process, not for a
  sandboxed camera extension doing so. The sentence in that older note
  that an extension "can `NSWorkspace.open` the container app" has no
  source and is not relied on.
- OBS launches nothing from its drivers on either system. NVIDIA Broadcast
  stays resident and sleeps (see `camera_in_use_auto_activation.md`).
- macOS: Apple DTS says the extension's Mach service "is not something you
  can use for XPC comms" and advises custom properties
  (<https://developer.apple.com/forums/thread/706184>). No source was found
  showing a camera extension launching its application (searched the
  forums for "CMIO extension launch container app" and OBS's extension for
  `NSWorkspace`).
- Not researched: systemd or D-Bus activation on Linux.

## 3. When the physical camera is released

- WirePlumber suspends idle video nodes after
  `session.suspend-timeout-seconds`, default 5 s (`pipewire/wireplumber`
  on gitlab.freedesktop.org, `src/scripts/node/suspend-node.lua` L101-141
  at `41be34de5847`).
- NVIDIA Broadcast sleeps after 30 s without consumers (per
  `camera_in_use_auto_activation.md`).
- No project was found that times the release to a browser renegotiating
  its stream, and none that releases with no grace at all.
  **Correction, 2026-12-03:** the second clause is wrong. Several
  programs release with no grace when their last consumer leaves, each
  fed an exact count by events: Chromium stops the device when the last
  client disconnects (tag 140.0.7339.80,
  `services/video_capture/video_source_impl.cc` L102-115, L193-205;
  `content/browser/renderer_host/media/video_capture_manager.cc`
  L918-940), Apple's camera-extension template and OBS's extension
  cancel their timer at the last `stopStreaming()`, and v4l2-relayd
  (`d6ec36a`, `src/v4l2-relayd.c` L311-318) disables its input pipeline
  on the usage event. Those that wait are idle managers that cancel on
  resume: WirePlumber 5 s, PulseAudio 5 s, USB autosuspend 2 s, NVIDIA
  Broadcast 30 s. The first clause stands.

## 4. Watching other cameras for use

- OverSight learns of hot-plug from the AVCapture connect and disconnect
  notifications, reads the "is running somewhere" property with
  `CMIOObjectGetPropertyData`, and comments that on M1 it "sometimes always
  says 'on'" (`objective-see/OverSight@58e4a643a320`, `AVMonitor.m`
  L139-142, L1263-1308).
- Hammerspoon listens on each device for that property and on
  `kCMIOHardwarePropertyDevices` (`Hammerspoon/hammerspoon@f3928953b584`,
  `extensions/camera/libcamera.m` L24-26, L141, L290, L407-419).
- Windows: `IMFSensorActivityMonitor` gives a process and streaming state
  per camera. Linux: v4l2loopback raises a client-usage event on its own
  devices (`v4l2loopback.c` L831, L2165-2175); i3status-rs
  (`greshake/i3status-rust`, see `camera_in_use_auto_activation.md` for
  the file) watches open and close and scans `/proc`, which misses
  applications reading through PipeWire. `IMFSensorActivityMonitor`:
  <https://learn.microsoft.com/en-us/windows/win32/api/mfidl/nn-mfidl-imfsensoractivitymonitor>.
- The macOS property carries no process identifier.

## 5. Sleep and wake

- gaze watches logind's `PrepareForSleep` and gates its camera on a
  sleeping flag (`crates/gazed/src/main.rs` L338, L373-395 at
  `0100d768d5c0`; the report did not record the owner, a code search
  finds that path in `GunduLabs/gaze`, not re-read).
- blink-cocoa stops its capture session on the workspace's will-sleep
  notification (`MyVideoWindowController.py` L487-488, L554-560 at
  `98711656cfec`).
- No virtual-camera project was found that handles wake explicitly
  (searched for `NSWorkspaceDidWakeNotification`, `WM_POWERBROADCAST`,
  `PBT_APMRESUMEAUTOMATIC`, `IORegisterForSystemPower` in OBS, OverSight,
  webcamoid and across GitHub).

## 6. Start at login

- `auto-launch` 0.6.0 (MIT): a LaunchAgent, an AppleScript login item or
  `SMAppService` on macOS; the `Run` key with `StartupApproved` on
  Windows; an XDG desktop file or a systemd user unit on Linux.
- CropCam offers `SMAppService.mainApp.register()` as a user toggle that
  does not depend on its extension's activation
  (`CropCam/App.swift` L60, L184-195, L388-393 at `24ba2a5582a7`; owner
  not recorded in the report, a search finds `neiltonline/cropcam`, not
  re-read).
- No project was found that registers login start only after its driver
  is installed (searched for `SMAppService.mainApp.register` together
  with `activationRequest`).

## macOS transport facts used by ADR-0011

- Feeder authentication: Apple DTS forum threads 72881, 681053, 853041
  (do not use a process identifier for security decisions; use the audit
  token); Fitzl, CVE-2020-14977
  (<https://theevilbit.github.io/posts/secure_coding_xpc_part5>);
  `CMIOExtensionClient` exposes `clientID`, a nullable `signingID` and
  `pid` only (SDK header `CMIOExtensionProperties.h`). OBS and tethercam
  accept any client; isocast pins one producer by client identifier and
  reports that the sandbox denies the signature lookup by process
  identifier; anarlog reads the signing identity through a private call.
- Rust bindings: moq-dev/studio uses `objc2-core-media-io` 0.3; proteus,
  camera-center and picoo-camera write `extern "C"` blocks by hand.

## 7. Starting the host on demand, with nothing resident (2026-11-30)

- macOS, launchd. `man xpc_events`: `com.apple.iokit.matching` and
  `com.apple.notifyd.matching` are the only supported event streams, and a
  job with `LaunchEvents` is launched when a notification of the given
  name is posted with `notify_post(3)`. `man 3 notify`: names live in a
  namespace shared by all clients; only `com.apple.system.*` and
  `user.uid.<uid>.*` are protected. Apple DTS: "If you want truly global
  notifications, use Darwin notifications", with a warning that several
  users can be logged in at once
  (<https://developer.apple.com/forums/thread/750543>). The camera
  extension's sandbox profile (`/System/Library/Sandbox/Profiles/cmioextension.sb`,
  through `system.sb`) allows the lookup of the notification centre and
  names no rule against posting; whether a post from the extension reaches
  a per-user agent was not tested, and no project doing it was found
  (searched the forums for "notify_post system extension LaunchAgent
  notifyd.matching").
- macOS, a resident helper. Apple DTS recommends "a lightweight agent that
  runs all time in every GUI login context", which starts the main program
  with `NSWorkspace`; a daemon launching an application is "actively
  unsupported" (<https://developer.apple.com/forums/thread/727396>).
  Nothing in macOS launches the containing application when a camera
  extension gets a client.
- Windows, DirectShow. akvirtualcamera's bridge, loaded inside the reader,
  starts its service with a detached `CreateProcessA` when it is not
  running (`webcamoid/akvirtualcamera@9cf77ae`, `ipcbridge.cpp` L829-848,
  `utils.cpp` L1656-1663). OBS, softcam and Unity Capture launch nothing.
  Chromium runs video capture in a utility process without a sandbox
  (`content_features.cc` L1171, `video_capture_service.mojom` L30 at
  `85705760`), so a launch from the filter is not blocked there; whether
  the child stays in the browser's job object was not tested.
- Windows, Media Foundation virtual camera. The source runs in the Frame
  Server service; Microsoft's sample talks to a resident tray process,
  which starts the application
  (<https://github.com/microsoft/Windows-Camera/tree/master/Samples/VirtualCamera>).
  A service needs LocalSystem and a privilege to start a process in the
  user's session (`WTSQueryUserToken`).
- Linux. v4l2-relayd is a resident system service that reacts to
  v4l2loopback's client-usage event (`gitlab.com/vicamo/v4l2-relayd` at
  `d6ec36a`, `v4l2-relayd.c` L312-319); that event goes only to a process
  that holds the device open (`v4l2loopback.c` L2165-2178), and systemd
  path or device units cannot see a reader opening a device. PipeWire was
  not researched.
- Quitting when idle. systemd's bus-activated services exit after 30 s
  (`DEFAULT_EXIT_USEC`, `src/basic/constants.h` L26); GApplication has
  `inactivity-timeout`; a COM local server shuts down when
  `CoReleaseServerProcess` returns 0. A job started by `LaunchEvents`
  receives the event, a manual start does not, which tells the two apart.
  No virtual camera was found that quits by itself.
