# Garim Camera for macOS (spike S1)

A minimal Core Media I/O camera extension, "Garim Camera", and the faceless
container app `Garim.app` that installs it. The extension shows a synthetic
test picture (a moving bar and the frame index as eight blocks) at 1280x720,
30 frames per second. It opens no camera and has no camera entitlement.
Plan: issue #14. Apple Silicon only, macOS 13 or later (ADR-0009).

## Layout

| Path | What |
| --- | --- |
| `CMakeLists.txt`, `Config/Version.cmake` | generates the Xcode project; no `.xcodeproj` is committed |
| `CameraExtension/` | the system extension: provider, device, stream, `TestPicture` (a static library so XCTest can host it) |
| `ContainerApp/` | `Garim.app`, a command-line tool in an app bundle |
| `Tests/` | XCTest for `TestPicture` |
| `scripts/` | `build.sh`, `sign.sh`, `notarize.sh` |

The usage description macOS shows for the extension is set in one place,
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
| 78 | not running from `/Applications` |

The tool's messages go to stderr and to the unified log (subsystem
`me.netwalk.garim`). The extension logs under
`me.netwalk.garim.camera-extension`: stream starts and stops with the client
count, client connects and disconnects, ignored format and frame-rate
requests, and failures to get a pixel buffer, draw the picture or make a
sample buffer (a run of pixel-buffer failures logs its first failure and
one line when frames resume); never frame content. The tool's messages are
development messages of a spike tool, not product UI, and are not
translated; the tool is replaced by the host app of lane B1.
