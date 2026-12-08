# Garim Camera for macOS

A minimal Core Media I/O camera extension, "Garim Camera", and the faceless
container app `Garim.app` that installs it and feeds it. The device has a
source stream (what applications read, 1280x720 BGRA at 30 frames per second)
and a sink stream (what a feeder writes into). Each tick the source sends the
newest frame the sink accepted if the feeder queued it within 333 ms (ten
frame intervals; counted from the earlier of its presentation time and its
arrival), else its placeholder: the neutral frame, every pixel mid-grey (B,
G, R 0x80, A 0xFF), the colour of garim-core's neutral frame and of the
Windows filter. Neither the extension nor the app opens a camera, and
neither has a camera entitlement. Plan: issue #14. Apple Silicon only
(ADR-0009, ADR-0013). The host bundle needs macOS 14 or later, because the
ONNX Runtime library it holds is built for 14.0. The extension and the tool
build for macOS 12.3 and have not been run below 14.

## Layout

| Path | What |
| --- | --- |
| `CMakeLists.txt`, `Config/Version.cmake` | generates the Xcode project; no `.xcodeproj` is committed |
| `CameraExtension/` | the system extension: provider, device, source and sink streams; the `TestPicture` library (the neutral picture, the frame policy, buffer acceptance, the sink rules, and the spike's pictures and block code for the tool's feeder; a static library so XCTest can host it) |
| `ContainerApp/` | `Garim.app`, a command-line tool in an app bundle; `Feeder.swift` holds the measurement modes |
| `Tests/` | XCTest for the `TestPicture` library |
| `HostApp/` | `Info.plist.in`, the host bundle's plist (see "The host bundle"), and `HostApp.entitlements`, the template of its app's entitlements (see "Sign and notarise") |
| `scripts/` | `build.sh`, `sign.sh`, `notarize.sh`; `bundle-host.sh`, `usage-string.sh` and `check-bundle.sh` for the host bundle, tested by `tests/check-bundle-test.sh`; `tests/extension-sources-test.sh` and `tests/extension-symbols-test.sh` prove what the extension no longer holds |

The usage description macOS shows for the extension comes from
`i18n/en/macos-extension.ftl` in the host bundle (`bundle-host.sh` sets
it); the development tool's bundle carries the development sentence of
`GARIM_SYSEXT_USAGE_DESCRIPTION` in `CMakeLists.txt`.

## Build and test

Needs CMake 3.28 or later and Xcode. CI builds with Xcode 26.5 on
`macos-26`; signed builds are made with the Xcode on the maintainer's Mac
(27.1 at the time of writing). Both must build without warnings.

```sh
scripts/build.sh [build number]   # unsigned, warnings as errors -> build/Release/Garim.app
xcodebuild -project build/GarimCamera.xcodeproj -scheme TestPicture \
    CODE_SIGNING_ALLOWED=NO SWIFT_TREAT_WARNINGS_AS_ERRORS=YES test
xcrun swift-format lint --strict --recursive .
```

The build number becomes `CFBundleVersion` of both bundles (default: seconds
since the epoch), so each signed build is newer than the installed one and
macOS replaces it.

## The host bundle

Beside the tool bundle above, the CMake target `GarimHostBundle` assembles
the host's bundle in ADR-0019's layout: the cargo-built host as
`Contents/MacOS/Garim`, the ONNX Runtime library in `Contents/Frameworks`,
the YuNet model in `Contents/Resources/models/yunet`, the face-landmark
model in `Contents/Resources/models/face_landmarks_detector`, the licence files
and each model's `MODEL_CARD.md` in
`Contents/Resources/licenses`, and this camera extension in
`Contents/Library/SystemExtensions`. The bundle's icon is
`Contents/Resources/Garim.icns`, the app icon of `assets/icon/` (see its
`SOURCES.md`), named by `CFBundleIconFile`. It is assembled unsigned, and it is
not what is installed today; that is still `build/Release/Garim.app`. The
target is not part of `scripts/build.sh`. Do not copy the host bundle over
`/Applications/Garim.app`: it would replace the tool bundle, and with it
the app that installed the camera extension, which may uninstall the
extension. A second copy elsewhere under `/Applications` (the hands-on
runs use `/Applications/Garim Host/`) still shares the tool bundle's
identifier and the extension's identifier, so starting it can ask to
replace the installed camera extension: that is done only hands-on, by the
maintainer. `sign.sh` signs the host bundle only with `--host` as the
first argument (see "Sign and notarise").

```sh
scripts/build.sh [build number]          # builds the tool bundle and configures build/
cmake -S . -B build -DGARIM_HOST_EXECUTABLE=<path to garim-app> \
    -DGARIM_ONNXRUNTIME_DIR=<directory with libonnxruntime.dylib, LICENSE, ThirdPartyNotices.txt>
xcodebuild -project build/GarimCamera.xcodeproj -target GarimHostBundle -configuration Release \
    CODE_SIGNING_ALLOWED=NO SWIFT_TREAT_WARNINGS_AS_ERRORS=YES GCC_TREAT_WARNINGS_AS_ERRORS=YES build
scripts/check-bundle.sh build/HostBundle/Garim.app --manifest ../../models/MANIFEST.toml --i18n ../../i18n
scripts/tests/check-bundle-test.sh       # the check's own tests, on synthetic bundles
```

The bundle lands in `build/HostBundle/Garim.app`. `bundle-host.sh` copies,
and writes only the camera usage description and the extension's (below); it prints each
input's path and SHA-256. `check-bundle.sh` prints one
line per violation and exits 1. A fresh build directory is configured by
`scripts/build.sh` first, which sets the deployment target; the `cmake`
line above only adds the two paths. The plist carries no window keys yet.

Two inputs of a release are not made by this build, and a development
bundle may go without them: the licence page `THIRD_PARTY_LICENSES.html`
(rendered by `cargo about` from `about.hbs`), given as
`-DGARIM_THIRD_PARTY_LICENCES=<file>`, and the line of
`Contents/Resources/licenses/SOURCE.txt`, given as
`-DGARIM_SOURCE="<repository URL> <tag or full commit id>"`, which names where
Garim's own source for this build is (GPL-3.0 section 6): the tag
`v<version>` for a release, the full commit id for a build without a tag.
The source of the bundled ONNX Runtime library is a separate matter; its
licence files travel in `Contents/Resources/licenses/onnxruntime/`.
`GARIM_SOURCE` reaches `bundle-host.sh` through Xcode's script phase, which
expands `$(...)`, so the value is a URL and a tag or commit id, nothing
else. `check-bundle.sh` checks both files when they are there and, with
`--release`, fails when either is missing: the page must hold the sentence
`about.hbs` writes and `</html>`, and not the template's `{{#each` (a
template not rendered);
`SOURCE.txt` must be exactly one line, with its newline, naming
`https://github.com/ndotcom/garim` and `v` followed by the bundle's
`CFBundleShortVersionString`. Without `--release` a full commit id is
accepted in place of the tag.

The plist files the app under `public.app-category.video`
(`LSApplicationCategoryType`, Apple's
[documentation](https://developer.apple.com/documentation/bundleresources/information-property-list/lsapplicationcategorytype)).
VLC sets that value
([`share/Info.plist.in` L39-40](https://github.com/videolan/vlc/blob/eb7f7c5513569e3a41cd0e6ee8e0d4dc3e98cf9b/share/Info.plist.in#L39-L40))
and so does IINA
([`iina.xcodeproj/project.pbxproj` L2914](https://github.com/iina/iina/blob/4b7494c1104e2abaecc3957fe38a0a0661b719af/iina.xcodeproj/project.pbxproj#L2914));
OBS sets no category at
[d6101e1a8a38447f10eddc434c30f347ea827452](https://github.com/obsproject/obs-studio/tree/d6101e1a8a38447f10eddc434c30f347ea827452)
(none in `frontend/cmake/macos/Info.plist.in`, `frontend/cmake/os-macos.cmake`
or `cmake/macos/*.cmake`).

It carries the line `Copyright © 2026 the Garim contributors. GPL-3.0-or-later.`
(`NSHumanReadableCopyright`, Apple's
[documentation](https://developer.apple.com/documentation/bundleresources/information-property-list/nshumanreadablecopyright)).
The year is fixed text, because a release is a tagged, reproducible input
and a year taken from the build's clock would make the same tag give
different bundles (VLC and OBS generate theirs at build time); it is
updated by hand in `HostApp/Info.plist.in` with the first release of a
year. Comparable apps word theirs as "Copyright © 2017-2026
Collider LI, et al. Released under GPLv3." (IINA,
[`iina.xcodeproj/project.pbxproj` L2915](https://github.com/iina/iina/blob/4b7494c1104e2abaecc3957fe38a0a0661b719af/iina.xcodeproj/project.pbxproj#L2915),
on three lines), "Copyright (c) @COPYRIGHT_YEARS@ VLC authors and VideoLAN"
(VLC,
[`share/Info.plist.in` L67](https://github.com/videolan/vlc/blob/eb7f7c5513569e3a41cd0e6ee8e0d4dc3e98cf9b/share/Info.plist.in#L67)),
"(c) 2012-${CURRENT_YEAR} Lain Bailey" (OBS,
[`cmake/macos/helpers.cmake` L68](https://github.com/obsproject/obs-studio/blob/d6101e1a8a38447f10eddc434c30f347ea827452/cmake/macos/helpers.cmake#L68)),
"Copyright © 2019-2026 Ryan Hanson. All rights reserved." (Rectangle,
[`Rectangle/Info.plist` L39](https://github.com/rxhanson/Rectangle/blob/99bfa5487867cea10961594d59a051359b0cc195/Rectangle/Info.plist#L39))
and "Copyright (c) 2020 Objective-See. All rights reserved." (LuLu,
[`LuLu/App/Info.plist` L28](https://github.com/objective-see/LuLu/blob/e6ebfb9a26bd7bf64e2eda4eeccbd0d0da871025/LuLu/App/Info.plist#L28)).
Garim's line follows IINA's form (the © sign, the holders, then the
licence) with a single year, and names its holders as VLC does, as the
project's authors rather than one person or company.

The bundle's plist declares macOS 14.0 (`GARIM_HOST_MINIMUM_SYSTEM_VERSION`
in `CMakeLists.txt`), set apart from the deployment target the Swift code
is compiled for (12.3, in `scripts/build.sh`). The requirement is the
bundle's 14.0; the macOS version the host binary itself is built for is
checked only to be no newer than the plist's. On a system older than 14 a
start through Finder gets the system's message (Apple's documentation of
[`LSMinimumSystemVersion`](https://developer.apple.com/documentation/bundleresources/information-property-list/lsminimumsystemversion)
says the system shows an alert). A binary started directly from a
shell is not gated by the system and is not supported there: loading the
library may fail, or something may fail later.

The bundle carries the camera usage description, the text macOS shows when
Garim asks for the camera: `NSCameraUsageDescription` in the plist (the
English text) and in `Contents/Resources/en.lproj/InfoPlist.strings` and
`Contents/Resources/ko.lproj/InfoPlist.strings`. The text comes from
`i18n/<language>/macos.ftl`; `bundle-host.sh` reads it with
`scripts/usage-string.sh`, which accepts only comment lines, blank lines
and the one message on one line, and fails the assembly on anything else.
It also refuses a text holding `{`, `}`, a control character, a bidi
control (U+202A-202E, U+2066-2069) or a zero-width space (U+200B): a guard
against the known reordering trick and against accidents, not a filter for
every invisible character; the wording itself is read by people before it
is merged. `check-bundle.sh` requires exactly this key, these two
languages and the plist's text equal to the English one. Two limits:

- That the permission prompt shows the Korean text on a Korean system is
  not proven without a real prompt. What is tested is that CoreFoundation
  picks `ko.lproj` for `ko-KR` and `ko` on this bundle, and `en.lproj` for
  `en-US` and `de-DE`.
- The prompt, and the text macOS draws for the app (the application menu,
  system dialogs), follow the language macOS chooses for the bundle (the
  system's language order, or the app's language in System Settings), not
  Garim's own language setting. With `ko.lproj` present, that text is
  Korean on a Korean system whatever Garim's setting says.

The extension's usage description (what System Settings shows where it
lists camera extensions) is English only: `bundle-host.sh` sets
`NSSystemExtensionUsageDescription` in the bundle's copy of the extension
to the message `extension-usage-description` of
`i18n/en/macos-extension.ftl`, read by `usage-string.sh --message`.
`check-bundle.sh` requires it not to be empty and, given
`--i18n <the repository's i18n directory>` (as `sign.sh --host` gives it),
to equal that text.

## Sign and notarise (maintainer's Mac)

```sh
scripts/sign.sh build/Release/Garim.app <app profile> <extension profile>
scripts/notarize.sh build/Release/Garim.app <notarytool keychain profile>
```

`sign.sh` takes the one "Developer ID Application" identity in the keychain
and reads the team identifier from it; the profiles are Developer ID
profiles for `me.netwalk.garim` and `me.netwalk.garim.camera-extension`. It
writes the team prefix into the entitlements (in a temporary directory) and
into the embedded extension's `CMIOExtensionMachServiceName`, then signs the
extension and the app with the hardened runtime and a secure timestamp and
checks the result. Identity strings are printed as `<TEAM>` and `<NAME>`.
Given three arguments, `sign.sh` signs the tool bundle above and refuses a
bundle that holds the runtime library or the models.

The host bundle is signed with `--host` as the first argument:

```sh
scripts/sign.sh --host build/HostBundle/Garim.app <app profile> <extension profile> [--minimum report]
```

Its first line names the host bundle and the app's entitlements file,
`HostApp/HostApp.entitlements` (the tool's entitlements and the camera).
Before it reads a profile or the identity it runs `check-bundle.sh` on the
bundle and stops if the bundle fails it ("nothing was signed"); `--host`
with a bundle that holds neither the runtime library nor the models is
refused. It signs the ONNX Runtime library first, with no entitlements,
then the extension, then the app, verifies all three (the library: this
team, a secure timestamp, no entitlements) and runs the check again on the
signed bundle. A bundle on which `sign.sh` did not end with `signed:` is
discarded and assembled again, not notarised: a failure once the profiles are being copied in
leaves a changed bundle (the profiles copied in, the extension's plist
edited, the library re-signed), and from that point its messages end with
"assemble the bundle again before signing". The order is proved only on a first
signing, so sign a freshly assembled bundle. `--minimum report` is not
needed for the pinned runtime library, which the plist's 14.0 covers; the
option remains for the time between pinning a library built for a newer
macOS and raising the declared minimum. Nothing in the bundle shows it was
used, so `sign.sh` says so at the start and at the end, and such a bundle
is not notarised or given to anyone.

The signed host bundle is still not installed for use. Where it may and
may not be copied is in "The host bundle" above.

## Install and remove

Activation works only for an app in `/Applications`:

```sh
ditto build/Release/Garim.app /Applications/Garim.app
/Applications/Garim.app/Contents/MacOS/Garim --install-extension   # then approve in System Settings
systemextensionsctl list
/Applications/Garim.app/Contents/MacOS/Garim --remove-extension
```

`--timeout <seconds>` (default 300) bounds the wait for an answer.

| Exit status | Meaning |
| --- | --- |
| 0 | the request completed |
| 1 | the request failed (the log names the error code) |
| 2 | no answer before the timeout |
| 3 | the request completes after a restart |
| 64 | bad arguments |
| 69 | `--feed`, `--watch-clients`: no Garim Camera device, or no sink stream |
| 70 | a Core Media I/O call failed (the message names its status) |
| 78 | not running from `/Applications` |

## Feed and measure

These modes need the extension installed and approved, not `/Applications`:

```sh
Garim --feed [--frames N] [--stall-after N] [--wrong-buffer]
Garim --watch-clients [--seconds N]
```

- `--feed` finds the device by its fixed UID, takes the stream whose
  direction is output as the sink, starts it and enqueues the fed picture
  at 30 Hz: a dark blue field with the frame number and the wall clock in
  milliseconds as two 64-block codes. A full queue drops the new frame.
  `--frames N` stops after N ticks, `--stall-after N` stops enqueueing after
  N ticks and stays alive, `--wrong-buffer` sends only buffers the extension
  must drop (640x480 BGRA, 1280x720 `420v`). A refused buffer shows only as
  the placeholder staying on the source stream: nothing counts or logs the
  refusal. Once the sink has started it prints the queue's capacity. On
  exit (also Ctrl-C) it prints ticks, frames sent, frames dropped because
  the queue was full, failed enqueues, frames still in the queue and the
  queue's capacity. It announces each Core Media I/O call before making it.
- `--watch-clients` prints every change of the client count with the time
  since the previous change, as the property listener delivers it; a
  once-a-second poll prints a line only when it saw a change the listener
  missed. Without `--seconds` it runs until interrupted. A poll line can
  appear just before the listener's own line for the same change, when the
  poll reads the new value before the listener's callback runs; that is not
  a missed notification.

The device's custom property, a read-only string:

| Property | Value |
| --- | --- |
| `4cc_gclc_glob_0000` | clients reading the source stream, in decimal; pushed on every change |

It carries a count, never frame content. The fed picture is synthetic. Any
local process may feed the sink (ADR-0011).

## Messages

The tool's messages go to stderr and to the unified log (subsystem
`me.netwalk.garim`). The extension logs under
`me.netwalk.garim.camera-extension`: stream starts and stops, client-count
changes, client connects and disconnects, sink sessions beginning and
ending, with the reason, each switch between the fed picture and the
placeholder, and ignored format and frame-rate requests; never frame
content. The tool's messages are development messages, not product UI, and
are not translated; the tool is a development target, never in the host
bundle (`check-bundle.sh`), and goes when lane B1's host replaces it.
