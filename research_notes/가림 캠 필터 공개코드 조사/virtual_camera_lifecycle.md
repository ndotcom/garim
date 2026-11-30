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
