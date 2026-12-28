<div align="center">

<img src="assets/icon/garim-256.png" width="128" alt="Garim">

# Garim

A free webcam filter for macOS and Windows that covers faces with a mask, a
mosaic or an emoji, and can replace the background. Meeting apps and
browsers see its output as a camera named **Garim Camera**.

Garim covers faces for appearance. It is not an anonymity tool.

English | [한국어](README.ko.md)

[![Latest release](https://img.shields.io/github/v/release/ndotcom/garim)](https://github.com/ndotcom/garim/releases/latest)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-blue)](LICENSE)
[![Platforms: macOS, Windows](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows-lightgrey)](#download)

<a href="https://github.com/ndotcom/garim/releases/latest"><img src="docs/images/main-mask-en.png" width="420" alt="Garim's window showing a person on a video call whose nose and mouth are covered by a drawn mask"></a>

</div>

## Download

| System | File | Where |
| --- | --- | --- |
| macOS 14 or later, Apple silicon | `Garim-<version>-macos-arm64.dmg` | [Latest release](https://github.com/ndotcom/garim/releases/latest) |
| Windows 10 (21H2) or later, x64 | `garim-<version>-windows-x64-setup.exe` | [Latest release](https://github.com/ndotcom/garim/releases/latest) |

Each file has a `.sha256` checksum file beside it. Linux is not released.
<!-- pending: 0.1.0 published -->

<details>
<summary>Install on macOS</summary>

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

</details>

The Windows Setup is not signed in this release.

<details>
<summary>Install on Windows (an unsigned Setup takes four deliberate steps)</summary>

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

</details>

## What it does

<img src="docs/images/main-mask-en.png" width="270" alt="Garim's window: the Mask style">
<img src="docs/images/main-mosaic-en.png" width="270" alt="Garim's window: the Mosaic style">
<img src="docs/images/main-emoji-en.png" width="270" alt="Garim's window: the Emoji style">

**Cover styles.** **Mask**: a 3D mask drawn over the lower half of your
face, in one of two shapes (**First**, **Second**) and six colours.
**Mosaic**: the face pixelated; fine, medium or coarse. **Emoji**: the face
covered by one of six emoji, or by **My picture**, a PNG or JPEG you choose.

<img src="docs/images/main-background-en.png" width="420" alt="Garim's window with the background behind the person replaced by a picture">

**Background**: as is, blurred, or replaced by a picture (24 come with
Garim).

<img src="assets/not-running/not-running.png" width="360" alt="Garim's icon and a crossed-out camera, the picture an app sees while Garim is not running">

Start-up, a camera change and any error send a plain grey picture, never the
raw camera picture. While Garim is not running, an app reading Garim
Camera sees a plain grey picture for up to ten seconds and then a picture
without words: Garim's icon and a crossed-out camera. On macOS an app that
opens Garim Camera starts Garim when it is not running, once you have opened
Garim's window yourself with Garim Camera switched on.

Settings has what happens when no face is found, the cover size (roomy,
snug, very roomy), the camera, the language and automatic updates. When no
face is found:

- **Blur the whole picture** (the default).
- **Turn the video off**: a black picture.
- **Freeze on the last scene** in which faces were covered, for at most a
  minute; then the video is off.
- **Show as is**. Garim asks before switching to it, and its window says so
  while it happens.

**Languages.** Garim's window follows your system language, and Settings
can fix another. English and Korean are written by the maintainer. The
other languages (German, French, Spanish and Brazilian Portuguese so far)
are machine-made translations that no
native speaker has read: corrections are welcome as
[issues](https://github.com/ndotcom/garim/issues) or pull requests. The
macOS camera prompt and the Windows Setup may still be in English where the
window already speaks your language.
<!-- pending: the list of languages, at each language slice -->

## 가림을 만든 이야기

소개팅에서 만난 분이 있는데, 저에게는 꼭 잘되고 싶은 소중한 분입니다. 얼마 전 하루에 일곱 시간씩 화상 수업을 들으면서 마스크를 계속 쓰고 있어야 해서 피부가 자꾸 상한다는 얘기를 들었어요.

해줄 수 있는 게 뭐가 있을까 고민하다가, 제가 할 줄 아는 건 결국 코드 짜는 일뿐이라 직접 만들게 되었습니다. 마스크를 쓰지 않아도 화면에서는 쓴 것처럼 보이면 조금이나마 편하시지 않을까 싶었거든요.

비슷한 고민을 하시는 분들도 많을 것 같아 누구나 무료로 쓰실 수 있게 열어두었습니다. 이용료 대신, 이 프로그램이 조금이라도 도움이 되셨다면 제가 그분과 예쁘게 잘될 수 있도록 잠시만 빌어주세요. 편하게 써 주시면 좋겠습니다.

## The Story Behind Garim

I recently went on a blind date with someone special—someone I really hope things work out with. Not long ago, she mentioned that wearing a mask through seven hours of video classes every day was really taking a toll on her skin.

I kept wondering what I could do to help. Since writing code is pretty much the only thing I’m good at, I decided to build this myself. I figured it might make things a little easier if it looked like you were wearing a mask on screen without actually having to put one on.

Knowing there are probably others dealing with the same problem, I decided to make it free for everyone. Instead of paying a fee, if this tool helps you out even a little, please take a moment to wish us luck. Enjoy!

## What Garim does not do

- **No face recognition.** Garim finds where faces are. It never works out
  who someone is, and it has no "only my face" mode.
- **No network**, except checking for and downloading updates
  ([Updates](docs/updates.md)). There is no telemetry.
- **No camera picture is recorded, saved or sent.** What Garim writes
  besides its settings and the updates it downloads is listed in
  [Privacy](docs/privacy.md).
- **It is not an anonymity tool.** Garim covers faces for how you look in a
  call; under Mask the eyes stay visible, and your voice and name are
  untouched.

## Good to know

- The eyes are not covered by the mask.
- After the start, Garim covers a face once it has found it steadily (about
  a third of a second), so a face that appears later may not be covered for
  a moment.
- Under Mask, after the first mask, Garim draws no blur box: a face that has
  no mask at that moment is sent as the camera sees it.
- Garim updates itself, and this is on by default.
- The Windows Setup is not signed in this release.
- The project has not run Garim on an x64 PC or on Windows 10.
  <!-- pending: restated when an x64 PC has run the released files -->

More: [All known limits](docs/known-limits.md) ·
[How covering works](docs/how-covering-works.md) ·
[Windows: what to know](docs/windows.md) · [Updates](docs/updates.md)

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
licences under Settings > Open-source licences. The pictures under
`docs/images/` are made from a stock photograph and are not under
GPL-3.0-or-later; their terms are in
[`docs/images/SOURCES.md`](docs/images/SOURCES.md).

가림 (Garim) is Korean for "covering".
