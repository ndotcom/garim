# 가림 (Garim)

> 가림은 웹캠 화면 속 얼굴을 마스크나 흐림으로 가려 주는 무료 프로그램이에요.
> 회의 앱에는 "Garim Camera"라는 카메라로 보여요. 0.1.0은 Apple 실리콘 Mac(macOS 14 이상)용이에요.
> 얼굴을 알아보는 기능은 없고, 화면을 저장하거나 보내지 않아요. 익명을 지켜 주는 도구는 아니에요.

Garim is a webcam filter that covers your face with a mask or a blur. Meeting
apps and browsers see its output as a camera named **Garim Camera**. It is free
software under GPL-3.0-or-later. 0.1.0, the first release, is for **macOS 14
or later on Apple silicon** only. Windows is built and tested in CI and will be
released later; Linux is paused. There are no dates.

## Install on macOS

1. Download `Garim-0.1.0-macos-arm64.dmg` and its checksum file
   `Garim-0.1.0-macos-arm64.dmg.sha256` from the
   [releases page](https://github.com/ndotcom/garim/releases); in their folder
   `shasum -a 256 -c Garim-0.1.0-macos-arm64.dmg.sha256` prints `OK`.
   <!-- pending: 0.1.0 published with its disk image -->
2. Open the disk image and drag Garim into Applications. Garim Camera can only
   be installed from the Applications folder.
3. Open Garim. It lives in the menu bar and has no Dock icon. The setup guide
   first asks you to turn on Garim Camera in System Settings (General > Login
   Items & Extensions > Camera Extensions on macOS 15 and later; Privacy &
   Security > Security on macOS 14). A "blocked" alert at this step is
   expected. Then it asks for camera access.
4. In your meeting app or browser, choose **Garim Camera** as the camera.

## What it does

**Cover styles** (the first control under the preview):

- **Mask**: a 3D health mask over the lower half of your face, in the colour
  chosen under **Mask colour** (six colours). The eyes stay visible by design.
  <!-- pending: the 3D mask switched on (#613, branch feat/mask-hold-on) -->
- **Face**: the whole face covered in one of the same six colours.
- **Mosaic**: the face pixelated; fine, medium or coarse.
- **Emoji**: the face covered by one of six emoji.

Settings also has the cover size (snug, roomy, very roomy), the camera, and
the language.

**When the face is lost** for a moment (a head turn, a hand), Garim keeps it
covered. When no face is found after that, the output follows the setting
**When no face is found**:

- **Blur the whole picture strongly** (the default).
- **Cover the whole picture** with a solid frame.
- **Freeze on the last picture** in which faces were covered, for at most a
  minute; then the whole picture is covered.
- **Show as is**. This is the only setting under which a bare face is sent on
  purpose. Garim asks before switching to it, and the window and menu bar
  warn while it happens.

0.1.0 has no person detector, so an empty room is never passed through:
after half a second of grey at start-up it gets the "When no face is found"
picture (by default, the whole picture strongly blurred).

Start-up, a camera change and any error send a plain grey picture, never the
raw camera picture. While Garim is not running, Garim Camera shows a plain
grey picture with no explanation.

**Menu bar**: Garim's icon shows its state. Its menu opens the window,
Settings and Help, and quits Garim. While an app is known to be using Garim
Camera, Quit asks you to stop the video in that app first. Quitting waits up
to 3 seconds for the camera to close. Garim opens your camera only while an
app is reading Garim Camera or Garim's window is open.

## What Garim does not do

- **No face recognition.** Garim finds where faces are. It never works out
  who someone is, and every face in the picture is covered.
- **No network**, except the update check you start with "Check now" in
  About: it asks GitHub whether a newer version exists and downloads and
  installs nothing. There is no telemetry.
- **Nothing is recorded or saved.** No camera frame is written or sent.
- **It is not an anonymity tool.** Garim covers your face for how you look in
  a call; under Mask the eyes stay visible, and your voice and name are untouched.

## Known limits of 0.1.0

The mask <!-- pending: the 3D mask switched on -->

- The eyes are not covered. On a small share of frames the mask's upper edge
  covers part of an eye, more often with the chin raised.
- On a deeply bowed head the mask can sit off the face for a few frames, and a
  little more of the chin can show. Where two faces overlap, one face's mask
  can be drawn over the other's blur.
- A face about 16 cm from the camera makes the picture stutter; so can two
  masked faces on a busy computer. No face goes out bare for it.
- While a mask cannot be trusted, that face is blurred, or the picture stands
  on an earlier covered frame for up to 11 seconds (1 second when others are
  masked). Turned to profile and staying there, the picture stands for up to
  11 seconds, then that face is blurred.
- With Mask, **Freeze on the last picture** usually shows the whole-picture
  cover.
- If masks cannot be used at all, faces stay blurred and only Garim's window
  says why. Choosing another style and then Mask again makes Garim try again.

- Now and then Garim blurs something in the background that is not a face
  (a shelf, a picture, a pattern), sometimes for several seconds. It covers
  whatever its face detector reports, and prefers a blur too many to a face
  left bare.

Setup and use

- If you turn on Garim Camera while Garim's window is closed, open the window
  once so Garim notices. If you turn Garim Camera off and on while Garim runs,
  allow camera access later in System Settings, or Garim asks to be reopened
  after setup, quit Garim and open it again. <!-- pending: "asks to be reopened" dropped if the second rehearsal proves the first-install fix -->
- A camera that has not been used for a while may send nothing for two to
  five seconds right after it starts. It is the camera waking; Garim shows
  its grey picture until frames come.
- If Garim Camera stops showing Garim's frames for a reason Garim cannot see,
  the meeting app shows grey while Garim's window still says the face is
  covered. If the other side sees grey, quit Garim and open it again. Where
  Garim can see it (Garim Camera has refused its frames for more than two
  seconds), the window says **Not connected**.
- Opening Garim at the moment it is quitting can do nothing; open it again.
  After Cmd-Q, the Dock's Quit or a log-out, the window can stay on screen,
  unchanging, for up to 3 seconds.
- To remove Garim, move it from Applications to the Trash; macOS then asks to
  remove Garim Camera too. Deleted another way, Garim Camera stays: put Garim
  back in Applications and remove it with the Finder. Settings stay in
  `~/Library/Application Support/garim/`.
  <!-- pending: verified at the second rehearsal -->
- Not in 0.1.0: Intel Macs, background replacement or blur, person detection,
  a high-contrast theme, text that follows the display scaling.

## Build from source

Garim is a Rust workspace (stable toolchain, edition 2024):

```sh
cargo build --workspace
cargo nextest run --workspace --all-features   # or: cargo test --workspace
cargo lint                                      # clippy, all targets, -D warnings
```

The macOS app bundle and the Garim Camera extension are built, signed and
installed as `platform/macos/README.md` describes; the extension only runs
from a signed app in `/Applications`.

## Reporting a problem

Open an issue at <https://github.com/ndotcom/garim/issues>. Please do not
attach pictures or recordings of real people; the repository is public.

## Licence and notices

Garim is licensed under GPL-3.0-or-later (`LICENSE`). Copied or ported code
and assets are listed in `THIRD_PARTY.md`; the bundled models and their
licences are in `models/` and `models/MANIFEST.toml`. The installed app
carries these licences in `Garim.app/Contents/Resources/licenses`.

가림 (Garim) is Korean for "covering".
