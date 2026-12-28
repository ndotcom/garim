# 가림 (Garim)

> 가림은 웹캠 화면 속 얼굴을 마스크, 모자이크, 이모지로 가려 주는 무료 프로그램이에요.
> 회의 앱에는 "Garim Camera"라는 카메라로 보여요. 0.1.0은 Apple 실리콘 Mac(macOS 14 이상)과 64비트 Windows 10·11(x64)용이에요.
> 얼굴을 알아보는 기능은 없고, 카메라 화면을 저장하거나 보내지 않아요. 익명을 지켜 주는 도구는 아니에요.

Garim is a webcam filter that covers faces with a mask, a mosaic or an emoji.
Meeting apps and browsers see its output as a camera named **Garim Camera**.
It is free software under GPL-3.0-or-later. 0.1.0, the first release, is for
**macOS 14 or later on Apple silicon** and for **Windows 10 (21H2) or later on
x64**. Linux is not released.

## 가림을 만든 이야기

소개팅에서 만난 분이 있는데, 저에게는 꼭 잘되고 싶은 소중한 분입니다. 얼마 전 하루에 일곱 시간씩 화상 수업을 들으면서 마스크를 계속 쓰고 있어야 해서 피부가 자꾸 상한다는 얘기를 들었어요.

해줄 수 있는 게 뭐가 있을까 고민하다가, 제가 할 줄 아는 건 결국 코드 짜는 일뿐이라 직접 만들게 되었습니다. 마스크를 쓰지 않아도 화면에서는 쓴 것처럼 보이면 조금이나마 편하시지 않을까 싶었거든요.

비슷한 고민을 하시는 분들도 많을 것 같아 누구나 무료로 쓰실 수 있게 열어두었습니다. 이용료 대신, 이 프로그램이 조금이라도 도움이 되셨다면 제가 그분과 예쁘게 잘될 수 있도록 잠시만 빌어주세요. 편하게 써 주시면 좋겠습니다.

## The Story Behind Garim

I recently went on a blind date with someone special—someone I really hope things work out with. Not long ago, she mentioned that wearing a mask through seven hours of video classes every day was really taking a toll on her skin.

I kept wondering what I could do to help. Since writing code is pretty much the only thing I’m good at, I decided to build this myself. I figured it might make things a little easier if it looked like you were wearing a mask on screen without actually having to put one on.

Knowing there are probably others dealing with the same problem, I decided to make it free for everyone. Instead of paying a fee, if this tool helps you out even a little, please take a moment to wish us luck. Enjoy!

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
2. Run Setup. It is **not signed** in this release. Where Smart App Control
   is on, Windows blocks an unsigned program it does not know, and Garim
   cannot be installed. Elsewhere it takes four deliberate steps, as seen
   with an earlier rehearsal's Setup in Microsoft Edge on Windows 11: in
   Edge's download list, the "…" menu and **Keep**, then the arrow beside
   Delete and **Keep anyway**; when the file is opened, "Windows protected
   your PC": **More info**, then **Run anyway**; then **Yes** to Windows'
   question about an unknown publisher.
   <!-- pending: restated for the published 0.1.0 file; Smart App Control's block not seen -->
   Setup asks for administrator rights, installs Garim for the whole computer
   in `C:\Program Files\Garim`, and registers Garim Camera. If the Microsoft
   Visual C++ runtime is missing or too old, Setup offers to download it from
   Microsoft and install it; nothing is downloaded until you press the
   button.
3. Open Garim from the Start menu. If camera access for desktop apps is off
   in Windows Settings, Garim's window says "Camera access is off" with
   **Open camera settings**; the picture comes by itself when you return
   to Garim after switching it on.
4. In your meeting app or browser, choose **Garim Camera** as the camera.

What to know on Windows:

- **Garim needs OpenGL 2.0.** On a computer whose graphics driver does not
  provide it (a PC without its graphics driver, some virtual machines, some
  remote-desktop sessions), Garim says that it cannot open its window and
  does not run; Garim Camera then shows only its picture for "Garim is not
  running" (below).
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
- **Closing Garim's window hides it to the notification area.** Garim keeps
  running there, and an app that opens Garim Camera gets Garim's picture
  (nothing is started for an app while the screen is locked). An app left
  reading Garim Camera keeps your camera on for as long as it reads; the
  tray icon shows it. For the first seconds after Garim starts, until
  Windows has confirmed the tray icon, closing the window quits Garim
  instead.
- While the window is minimised, closed to the notification area, or shows
  Settings, Help or a screen opened from Settings, and until Windows has
  confirmed the tray icon, **Show as is** and **Off** are not used: soon
  **Blur the whole picture** is used in place of **Show as is**, and faces
  are covered in place of **Off**.
- A left click on the tray icon opens the window; a right click opens the
  menu.
- ARM64 PCs are not supported in 0.1.0: Setup refuses them.
- **What was and was not tried before this release.** Setup was built and
  tested on GitHub's Windows machines and looked at in a Windows 11
  virtual machine on ARM64 (the x64 program under emulation, on the virtual
  machine's own graphics). There Edge, Firefox and Zoom listed Garim Camera
  and showed its picture, with nobody in view. The project has not run
  Garim on an x64 PC or on Windows 10, so no graphics driver of Intel, AMD
  or NVIDIA has been seen to draw Garim's window; nor with a standard
  (non-administrator) account, with Teams, or with a covered face seen in
  a meeting app on Windows.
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
  PNG or JPEG you choose. What the emoji or picture does not reach, lags
  behind or leaves transparent stays visible.
- **Off**: faces are not covered. Garim does not ask before this choice
  and does not keep it: it ends when you choose another style or start
  Garim again.

**Background**: as is, blurred, or replaced by a picture (24 come with
Garim). The person's outline is drawn a little inside the person, so that
no band of the room shows round it: thin things at the outline (a
headset's microphone boom, a strand of hair, a finger held apart) may not
be drawn, and a narrow gap (between an arm and the body, between fingers)
may show the room. With the blurred background a soft glow of the person's
own colours stays round the outline.

Settings has what happens when no face is found, the cover size (roomy,
snug, very roomy), the camera, the language and automatic updates.

**Which faces are covered.** Garim treats something as a face only once
its detector is fairly sure of it (a score of 0.45). Faces already in the
picture when the camera starts are covered as soon as they are detected so
(under Mask, blurred until the first mask). After that Garim covers a face
once it has found it steadily (about a third of a second). So a face that
appears later (someone who comes into the picture, or your own face after
a quick move) may not be covered for a moment, and a face Garim finds only
now and then may stay uncovered. A face whose detections all score lower
(seen in hard cases: a far face partly hidden, a face lying sideways, a
small face at the picture's edge) is not covered until one reaches that
score, also at the start: alone in the
picture, it gets the "When no face is found" picture; beside a covered
face, it is sent uncovered. Meanwhile Garim goes on saying that faces are
covered. This holds under every cover style. The other way round, an
object the detector takes for a face (seen: hands) is covered.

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
raw camera picture. While Garim is not running, an app reading Garim
Camera sees a plain grey picture for up to ten seconds and then a picture
without words: Garim's icon and a crossed-out camera.

**The Mask style** works differently from the others, on purpose. When the
camera starts, a face is blurred until its first mask is drawn. From then
on Garim draws no blur box: a face that has no mask at that moment is sent
as the camera sees it. That is a third person (Garim masks at most two
faces), a face turned too far, a face that has just appeared, or a face
that comes back after being out of sight. When a face's mask can no longer
be trusted, the picture may first stand still on an earlier frame for up to 11 seconds (1
second when another face is masked); after that the face shows without its
mask until Garim can place it again. Once such a face has shown for about a
second in all, Garim's
window says "A face isn't masked right now, so it is showing", and only
while the window shows the picture; nothing says it while the window is
closed, and the rest of the window and the tray go on saying faces are
covered. With Mosaic or Emoji, a third face and a face turned far aside
are covered too; a face that has just appeared can still show for
a moment under every style.

**Menu bar and tray**: Garim's icon shows its state. Its menu opens the
window, Settings and Help, and quits Garim. While an app is known to be
using Garim Camera, Quit asks first: **Keep using Garim** or **Quit
anyway**; after a quit that app no longer gets your video. On
macOS a click on the icon opens the menu, and Garim opens your camera only
while an app is reading Garim Camera or Garim's window shows its main
screen.

**On macOS an app can start Garim.** Once you have opened Garim's window
yourself with Garim Camera switched on, an app that opens Garim Camera
starts Garim when it is not running. That Garim has no window (its icon is
in the menu bar), sends its picture a few seconds later, and quits by
itself about 30 seconds after the last app stops reading; once you open
its window it stays. For this macOS keeps a background item for Garim and
shows its own notice about it once; you can switch it off under System
Settings > General > Login Items & Extensions. Without camera access
granted, such a start sends nothing and ends after 30 seconds.

## Updates

Garim updates itself, and this is **on by default**, also on a fresh
install before you have opened Settings. About once a day, and shortly after
it starts, Garim asks GitHub whether a newer version exists; GitHub and the
services that vouch for its certificate can see your computer's IP address,
and your network's name service can see which site is asked. Garim sends no identifier and nothing about you or your camera.
A Garim that an app started on macOS asks nothing until you open its
window.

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
  then Setup starts and Windows asks for administrator rights. Garim closes
  for Setup, which starts it again afterwards. Each version is tried by itself
  once; if it was not installed and Garim still runs, the strip under the
  picture says "The update was not installed. Settings, then Version, says
  what to do", and the Version screen offers **Install now**. This was measured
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
- **No network**, except checking for and downloading updates (above).
  There is no telemetry.
- **No camera picture is recorded, saved or sent.** Besides its settings
  and the updates it downloads, Garim writes a copy of the picture you
  chose for **My picture**, in its settings folder; and, on macOS when a
  background effect is used, a compiled copy of a bundled model (about
  32 MB) in your cache folder, which stays when Garim is moved to the
  Trash.
- **It is not an anonymity tool.** Garim covers faces for how you look in a
  call; under Mask the eyes stay visible, and your voice and name are
  untouched.

## Known limits of 0.1.0

The mask

- The eyes are not covered. The mask's upper edge can cover the inner
  corners of the eyes (on up to about a fifth of masked frames in some
  recordings), more often with the chin raised, and the very tip of the
  chin can show. On a small face the lower lip's lower edge can show below
  the mask; with the head about 10 cm from the camera, a few pixels at the
  second shape's side edge can be bare.
- A mask kept on a face turned far aside can leave the nose uncovered. Such
  a frame can stand for up to 11 seconds (1 second beside other masked
  faces), or be the frame held by **Freeze on the last scene**.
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
  come; after ten seconds with no picture the window shows the camera row
  with **Try again**.
- If the other side sees grey while Garim's window says the face is covered,
  quit Garim and open it again. Where Garim can see that Garim Camera is not
  taking its frames, the window says **Not connected**.
- macOS: to remove Garim, move it from Applications to the Trash; macOS then
  asks to remove Garim Camera too. Settings stay in
  `~/Library/Application Support/garim/`, and macOS keeps its record of
  Garim's background item.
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
