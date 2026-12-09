# 가림 (Garim)

> 가림은 웹캠 화면 속 얼굴을 마스크나 흐림으로 가려 주는 무료 프로그램이에요.
> 회의 앱에는 "Garim Camera"라는 카메라로 보여요. 0.1.0은 Apple 실리콘 Mac(macOS 14 이상)용이에요.
> 얼굴을 알아보는 기능은 없고, 화면을 저장하거나 보내지 않아요. 익명을 지켜 주는 도구는 아니에요.

Garim is a webcam filter that covers your face with a mask or a blur. Meeting
apps and browsers see its output as a camera named **Garim Camera**. It is free
software under GPL-3.0-or-later.

## Status

0.1.0 is the first release. It is for **macOS 14 or later on Apple silicon**
only. Windows is built and tested in CI and will be released later. Linux is
paused. There are no dates.

## Install on macOS

1. Download `Garim-0.1.0-macos-arm64.dmg` from the
   [releases page](https://github.com/ndotcom/garim/releases).
   <!-- pending: 0.1.0 published with its disk image -->
2. Open the disk image and drag Garim into Applications. Garim Camera can only
   be installed from the Applications folder.
3. Open Garim. It lives in the menu bar and has no Dock icon.
4. The setup guide asks you to turn on Garim Camera in System Settings
   (General > Login Items & Extensions > Camera Extensions on macOS 15 and
   later; Privacy & Security > Security on macOS 14). A "blocked" alert at
   this step is expected.
5. Allow Garim to use the camera when macOS asks.
6. In your meeting app or browser, choose **Garim Camera** as the camera.

## What it does

**Cover styles** (the first control under the preview):

- **Mask**: a 3D health mask over the nose, mouth and chin, in the colour you
  choose (six colours). The eyes stay visible by design.
  <!-- pending: mask_hold switched on (crates/garim-app/src/settings.rs) -->
  <!-- pending: #604, the 3D mask takes the chosen colour -->
- **Face**: the whole face covered in one of the same six colours.
- **Mosaic**: the face pixelated; fine, medium or coarse.
- **Emoji**: the face covered by one of six emoji.

Settings also has the cover size (snug, roomy, very roomy), the camera, and
the language.

**When the face is lost for a moment** (a head turn, a hand), Garim keeps it
covered and enlarges the cover for a short grace period. Under Mask, a face
whose mask cannot be placed right now is blurred, or the picture stands still
on an earlier covered frame for at most 11 seconds.
<!-- pending: mask_hold switched on (the blur and the standing picture apply only with it) -->

**When no face is found** after that, the output follows your setting:

- Blur the whole picture strongly (the default).
- Cover the whole picture with a solid frame.
- Freeze on the last picture in which every face was covered, for at most a
  minute; then the whole picture is covered.
- Show as is. This is the only setting under which a bare face is sent on
  purpose. Garim asks before switching to it, and the window and menu bar
  warn while it happens.

0.1.0 has no person detector, so an empty room is treated the same way: after
start-up it gets the face-not-found picture (by default, blurred).

Start-up, a camera change and any error send a plain grey picture, never the
raw camera picture. While Garim is not running, Garim Camera shows a plain
grey picture too.

**Backgrounds**: 0.1.0 does not replace or blur the background.

**Menu bar**: Garim's icon shows its state. Its menu opens the window,
Settings and Help, and quits Garim. While an app is known to be using Garim
Camera, Quit asks you to stop the video in that app first.

**Camera use**: Garim opens your camera only while an app is reading Garim
Camera or Garim's window is open.

## What Garim does not do

- **No face recognition.** Garim finds where faces are. It never works out
  who someone is, and every face in the picture is covered.
- **No network**, except the update check: a "Check now" button in About,
  off until you press it. It asks GitHub once whether a newer version exists
  and offers to open the releases page. It downloads and installs nothing.
  There is no telemetry.
- **Nothing is recorded or saved.** No camera frame is written to disk or
  sent anywhere.
- **It is not an anonymity tool.** Garim covers your face for how you look in
  a call. The eyes stay visible under Mask, and your voice and name are
  untouched.

## Known limits of 0.1.0

- The eyes are visible under Mask, and on a small share of frames the mask's
  upper edge covers part of an eye. <!-- pending: mask_hold switched on -->
- On a deeply bowed head the mask can sit off the face on a few frames.
  <!-- pending: mask_hold switched on -->
- A face very near the camera (about 16 cm) makes the picture stutter.
  <!-- pending: mask_hold switched on -->
- While a mask cannot be trusted, the picture may stand still for up to 11
  seconds, or the face is blurred instead of masked.
  <!-- pending: mask_hold switched on -->
- If you turn on Garim Camera in System Settings while Garim's window is
  closed, open Garim's window once so it notices.
- An empty room is never passed through (see above).

## Build from source

Garim is a Rust workspace (stable toolchain, edition 2024):

```sh
cargo build --workspace
cargo nextest run --workspace --all-features   # or: cargo test --workspace
cargo lint                                      # clippy, all targets, -D warnings
cargo fmt --all
```

The macOS app bundle and the Garim Camera extension are built, signed and
installed as `platform/macos/README.md` describes. The camera extension only
runs when the app is signed and installed in `/Applications`.

## Reporting a problem

Open an issue at <https://github.com/ndotcom/garim/issues>. Please do not
attach pictures or recordings of real people; the repository is public.

## Licence and notices

Garim is licensed under GPL-3.0-or-later (`LICENSE`). Copied or ported code
and assets are listed in `THIRD_PARTY.md`; the bundled models and their
licences are in `models/` and `models/MANIFEST.toml`. The installed app
carries these licences in `Garim.app/Contents/Resources/licenses`.

## The name

가림 (Garim) is Korean for "covering".
