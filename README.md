# 가림 (Garim)

> 가림은 웹캠 화면 속 얼굴을 마스크, 모자이크, 이모지로 가려 주는 무료 프로그램이에요.
> 회의 앱에는 "Garim Camera"라는 카메라로 보여요. 0.1.0은 Apple 실리콘 Mac(macOS 14 이상)과 64비트 Windows 10·11(x64)용이에요.
> 얼굴을 알아보는 기능은 없고, 카메라 화면을 저장하거나 보내지 않아요. 익명을 지켜 주는 도구는 아니에요.

Garim is a webcam filter that covers faces with a mask, a mosaic or an emoji.
Meeting apps and browsers see its output as a camera named **Garim Camera**.
It is free software under GPL-3.0-or-later. 0.1.0, the first release, is for
**macOS 14 or later on Apple silicon** and for **Windows 10 (21H2) or later on
x64**. Linux is not released.

## Install on macOS

1. Download `Garim-0.1.0-macos-arm64.dmg` and its checksum file
   `Garim-0.1.0-macos-arm64.dmg.sha256` from the
   [releases page](https://github.com/ndotcom/garim/releases); in their folder
   `shasum -a 256 -c Garim-0.1.0-macos-arm64.dmg.sha256` prints `OK`.
   <!-- pending: 0.1.0 published -->
2. Open the disk image and drag Garim into Applications, with the Finder.
   Garim Camera can only be installed from `/Applications`, and a Garim that
   runs from anywhere else (the disk image, Downloads, a copy made another
   way) cannot update itself; it says so in its window.
3. Open Garim. It lives in the menu bar and has no Dock icon. The setup guide
   first asks you to turn on Garim Camera in System Settings (General > Login
   Items & Extensions > Camera Extensions on macOS 15 and later; Privacy &
   Security > Security on macOS 14). A "blocked" alert at this step is
   expected. Then it asks for camera access.
4. In your meeting app or browser, choose **Garim Camera** as the camera.

## Install on Windows

1. Download `garim-0.1.0-windows-x64-setup.exe` and its checksum file
   `garim-0.1.0-windows-x64-setup.exe.sha256` from the
   [releases page](https://github.com/ndotcom/garim/releases). In PowerShell,
   `Get-FileHash garim-0.1.0-windows-x64-setup.exe` prints the SHA-256 the
   checksum file holds (upper or lower case makes no difference).
   <!-- pending: 0.1.0 published -->
2. Run Setup. It is **not signed** in this release, so Windows may warn that
   the publisher is unknown, and Smart App Control, where it is on, may block
   it. <!-- pending: what SmartScreen and Smart App Control show for the published file -->
   Setup asks for administrator rights, installs Garim for the whole computer
   in `C:\Program Files\Garim`, and registers Garim Camera. If the Microsoft
   Visual C++ runtime is missing or too old, Setup offers to download it from
   Microsoft and install it; nothing is downloaded until you press the
   button.
3. Open Garim from the Start menu. If the camera does not open, turn on
   camera access for desktop apps in Windows Settings (Privacy & security >
   Camera). <!-- pending: the UI lane confirms what Garim shows then -->
4. In your meeting app or browser, choose **Garim Camera** as the camera.

What to know on Windows:

- **Garim needs OpenGL 2.0.** On a computer whose graphics driver does not
  provide it (a PC without its graphics driver, some virtual machines, some
  remote-desktop sessions), Garim says that it cannot open its window and
  does not run; Garim Camera then shows only its plain grey picture.
  Updating the graphics driver, or turning on the virtual machine's 3D
  acceleration, may fix it.
- **If the window opens but stays empty or black**, the graphics driver is
  not showing what Garim draws. Install the current driver from the maker
  of your graphics hardware or of your PC, restart Windows and start Garim
  again. Garim still runs meanwhile: quit it from its icon in the
  notification area (if an app is using Garim Camera, stop the video in
  that app first: Garim's question about quitting would appear in the
  window you cannot see). If the window stays empty with a current driver,
  please tell us the graphics hardware and the driver's version in an
  issue.
- **Closing Garim's window quits Garim.** If an app is known to be using
  Garim Camera, Garim asks first ("Quit Garim?"); after a quit that app gets
  the plain grey picture. Keep the window open or minimised while you are in
  a call. An app that starts using Garim Camera while Garim's main screen is
  not shown (the window minimised, or open on Settings) gets the plain grey
  picture until the main screen is shown.
- While the window is not shown, **Show as is** acts as **Blur the whole
  picture**, and **Off** as the cover style you chose before.
- A left click on the tray icon opens the window; a right click opens the
  menu.
- ARM64 PCs are not supported in 0.1.0: Setup refuses them.
- **What was and was not tried before this release.** Setup was installed,
  upgraded and removed only on automated test machines running Windows
  Server 2022 and 2025. Garim's window and picture were looked at in a
  Windows 11 virtual machine on ARM64 (the x64 program under emulation, on
  the virtual machine's own graphics), with Edge and Chrome and one camera.
  No Windows 10 PC and no x64 Windows 11 PC ran this release before it was
  published, so no graphics driver of Intel, AMD or NVIDIA has been seen to
  draw Garim's window; neither was it tried by a user who is not an
  administrator, or with Teams or Zoom.
  <!-- pending: restated when an x64 PC has run the released files -->
- To remove Garim, use **Installed apps** (Windows 11) or **Apps &
  features** (Windows 10) in Windows Settings. The uninstaller refuses while
  Garim or an app using Garim Camera is running, and names the programs; it
  leaves your settings file.

## What it does

**Cover styles**

- **Mask**: a 3D mask drawn over the lower half of your face, in one of two
  shapes (**First**, **Second**) and six colours. The eyes stay visible by
  design.
- **Mosaic**: the face pixelated; fine, medium or coarse.
- **Emoji**: the face covered by one of six emoji, or by **My picture**, a
  PNG or JPEG you choose.
- **Off**: faces are not covered. Garim does not keep this choice: it ends
  when you choose another style or start Garim again.

**Background**: as is, blurred, or replaced by a picture (24 come with
Garim). The person's outline is drawn a little inside the person, so that
no band of the room shows round it: thin things at the outline (a
headset's microphone boom, a strand of hair, a finger held apart) may not
be drawn, and a narrow gap (between an arm and the body, between fingers)
may show the room. With the blurred background a soft glow of the person's
own colours stays round the outline.

Settings has what happens when no face is found, the cover size (roomy,
snug, very roomy), the camera, the language and automatic updates.

**Which faces are covered.** Faces already in the picture when the camera
starts are covered at once (under Mask, blurred until the first mask).
After that Garim covers a face once it has found it steadily (about a third
of a second). So a face that appears later (someone who comes into the
picture, or your own face after a quick move) may not be covered for a
moment, and a face Garim finds only now and then may stay uncovered.
Meanwhile Garim goes on saying that faces are covered. This holds under
every cover style.

**When no face is found**, the output follows the setting of that name:

- **Blur the whole picture** (the default).
- **Turn the video off**: a black picture.
- **Freeze on the last scene** in which faces were covered, for at most a
  minute; then the video is off.
- **Show as is**. Apart from **Off**, this is the only setting whose
  purpose is to send a bare face. Garim asks before switching to it, and its
  window says so while it happens.

0.1.0 has no person detector, so an empty room is not passed through: it
gets the "When no face is found" picture (by default, the whole picture
blurred).

Start-up, a camera change and any error send a plain grey picture, never the
raw camera picture. While Garim is not running, Garim Camera shows a plain
grey picture with no explanation.

**The Mask style** works differently from the others, on purpose. When the
camera starts, a face is blurred until its first mask is drawn. From then
on Garim draws no blur box: a face that has no mask at that moment is sent
as the camera sees it. That is a third person (Garim masks at most two
faces), a face turned too far, a face that has just appeared, or a face
that comes back after being out of sight. When your own mask cannot be trusted, the
picture first stands still on an earlier frame for up to 11 seconds (1
second when another face is masked); after that the face shows without its
mask until Garim can place it again. Once that has lasted a second, Garim's
window says "A face isn't masked right now, so it is showing", and only
while the window shows the picture; nothing says it while the window is
closed, and the rest of the window and the tray go on saying faces are
covered. With Mosaic or Emoji, a third face and a face whose mask could not
be placed are covered too; a face that has just appeared can still show for
a moment under every style.

**Menu bar and tray**: Garim's icon shows its state. Its menu opens the
window, Settings and Help, and quits Garim. While an app is known to be
using Garim Camera, Quit asks first: **Keep using Garim** or **Quit
anyway**; after a quit that app no longer gets your video. On
macOS a click on the icon opens the menu, and Garim opens your camera only
while an app is reading Garim Camera or Garim's window shows its main
screen.

## Updates

Garim updates itself, and this is **on by default**, also on a fresh
install before you have opened Settings. About once a day, and shortly after
it starts, Garim asks GitHub whether a newer version exists; GitHub and the
services that vouch for its certificate can see your computer's IP address,
and your network's name service can see which site is asked. Garim sends no identifier and nothing about you or your camera.

- What it downloads is checked against release information signed with
  Garim's update key before it is used. On macOS the new app must also be
  signed by the same developer and notarised by Apple. The Windows Setup is
  not signed in this release; it is checked against the signed release
  information only.
- On macOS a new version is installed while Garim's window is closed and no
  app has used Garim Camera for five minutes.
- On Windows, when you open Garim's window and no app is using Garim
  Camera, a row over the preview says "Installing 0.1.1 in a moment." (with
  the new version's number) for eight seconds, with **Skip this version**;
  then Setup starts and Windows asks for administrator rights. Setup closes
  Garim and starts it again afterwards. Each version is tried by itself
  once; if it was not installed, the Version screen says so and offers
  **Install now** (nothing on the main screen says it). This was measured
  for a user who is an administrator of the PC, also with Windows 11's
  Administrator protection on; it has not been tried for a standard user
  who approves with an administrator's password.
  If an upgrade fails half-way, Setup does not put the old version back:
  install Garim again from the releases page.
- To turn it off: Settings > Automatic updates > Off. "Check now" under
  Version still works.

## What Garim does not do

- **No face recognition.** Garim finds where faces are. It never works out
  who someone is, and it has no "only my face" mode.
- **No network**, except the update check above. There is no telemetry.
- **No camera picture is recorded, saved or sent.** Two files Garim does
  write: a copy of the picture you chose for **My picture**, in its settings
  folder; and, on macOS when a background effect is used, a compiled copy of
  a bundled model (about 32 MB) in the system's cache folder, which stays
  when Garim is moved to the Trash.
- **It is not an anonymity tool.** Garim covers faces for how you look in a
  call; under Mask the eyes stay visible, and your voice and name are
  untouched.

## Known limits of 0.1.0

The mask

- The eyes are not covered. On a small share of frames the mask's upper edge
  covers part of an eye, more often with the chin raised, and the very tip
  of the chin can show.
- On a deeply bowed head the mask can sit off the face for a few frames.
- A face about 16 cm from the camera makes the picture stutter; so can two
  masked faces on a busy computer.
- With Mask, **Freeze on the last scene** can show the black picture instead
  of a frozen scene.
- If masks cannot be used at all, faces stay blurred and only Garim's window
  says why. Choosing another style and then Mask again makes Garim try again.

Setup and use

- macOS: if you turn Garim Camera off and on in System Settings while Garim
  runs, or the setup guide cannot finish, quit Garim and open it again; the
  guide's last screen says what else to try.
  <!-- pending: restated from the set-up screens as released -->
- A camera that has not been used for a while may send nothing for a few
  seconds right after it starts. Garim shows its grey picture until frames
  come.
- If the other side sees grey while Garim's window says the face is covered,
  quit Garim and open it again. Where Garim can see that Garim Camera is not
  taking its frames, the window says **Not connected**.
- macOS: to remove Garim, move it from Applications to the Trash; macOS then
  asks to remove Garim Camera too. Settings stay in
  `~/Library/Application Support/garim/`.
  <!-- pending: verified on the published 0.1.0 -->
- Not in 0.1.0: Intel Macs, Windows on ARM64, Linux, person detection, a
  high-contrast theme, text that follows the display scaling.

## Build from source

Garim is a Rust workspace (stable toolchain, edition 2024):

```sh
cargo build --workspace
cargo nextest run --workspace --all-features   # or: cargo test --workspace
cargo lint                                      # clippy, all targets, -D warnings
```

The macOS app bundle and the Garim Camera extension are built, signed and
installed as `platform/macos/README.md` describes; the extension only runs
from a signed app in `/Applications`. The Windows filter and Setup are built
as `platform/windows/installer/README.md` describes.

## Reporting a problem

Open an issue at <https://github.com/ndotcom/garim/issues>. Please do not
attach pictures or recordings of real people; the repository is public.

## Licence and notices

Garim is licensed under GPL-3.0-or-later (`LICENSE`). Copied or ported code
and assets are listed in `THIRD_PARTY.md`; the bundled models and their
licences are in `models/` and `models/MANIFEST.toml`. Garim shows these
licences under Settings > Open-source licences.

가림 (Garim) is Korean for "covering".
