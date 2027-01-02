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
| `CameraExtension/VERSION` | the camera extension's own version and the digest of what is built into it (see "The extension's own version") |
| `CameraExtension/` | the system extension: provider, device, source and sink streams; the `TestPicture` library (the neutral picture, the frame policy, buffer acceptance, the sink rules, and the spike's pictures and block code for the tool's feeder; a static library so XCTest can host it) |
| `ContainerApp/` | `Garim.app`, a command-line tool in an app bundle; `Feeder.swift` holds the measurement modes |
| `Tests/` | XCTest for the `TestPicture` library |
| `HostApp/` | `Info.plist.in`, the host bundle's plist (see "The host bundle"), and `HostApp.entitlements`, the template of its app's entitlements (see "Sign and notarise") |
| `scripts/` | `build.sh`, `sign.sh`, `notarize.sh`; `bundle-host.sh`, `usage-string.sh` and `check-bundle.sh` for the host bundle, tested by `tests/check-bundle-layout-test.sh`, `tests/check-bundle-identity-test.sh` and `tests/check-bundle-contents-test.sh` (their fixture: `tests/check-bundle-fixture.sh`); `release.sh`, `make-dmg.sh`, `fetch-licence-page.sh` (each tested by `tests/<name>-test.sh`) and `lib-identity.sh` (the signing identity, shared with `sign.sh`) and `lib-update-entry.sh` (the developer team entry and the update requirement, tested by `tests/lib-update-entry-test.sh`) for a release, see "Release"; `tests/notarize-test.sh` for `notarize.sh`; `tests/extension-sources-test.sh` and `tests/extension-symbols-test.sh` prove what the extension no longer holds |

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
macOS replaces it. `Config/Version.cmake` refuses a build number equal to
the workspace version or to the extension's version: such a development
bundle, or its extension, would read as a release's.

## The extension's own version

The camera extension carries a version of its own, not the app's
(ADR-0019 and ADR-0012, amendments of 2026-12-16). macOS replaces an
installed extension only when the bundle's version identifiers differ from
the installed copy's; equal, it keeps the installed copy. Each replacement
ends the running extension, so a release that does not change the
extension leaves the installed one alone.

`CameraExtension/VERSION` holds exactly three lines:

```
version = 1.0.1
inputs = <64 lower-case hex digits>
profile-expires = <YYYY-MM-DD>
```

`inputs` is what `scripts/extension-inputs.sh <repository root>` prints:
a SHA-256 over every Swift file CMake compiles into the extension, its
`Info.plist.in` and entitlements, `i18n/en/macos-extension.ftl`,
`scripts/usage-string.sh`, the parts of `CMakeLists.txt` and
`scripts/bundle-host.sh` between their `# extension-inputs: begin` and
`# extension-inputs: end` lines, the lines of `bundle-host.sh` that pick
the extension's usage text (its `extension_text=` assignment), and the
deployment target of
`scripts/release.sh` (which `scripts/build.sh` repeats). Outside the
marked part of `CMakeLists.txt` the extension's targets (`CameraExtension`,
`TestPicture`) appear only as a path or in the few mentions the script
lists, no `CMAKE_XCODE_ATTRIBUTE_` is set, and nowhere is
`set_source_files_properties` used; whole-line comments are free. The
digest does not see the toolchain, `Config/Version.cmake`, the lines of
`CMakeLists.txt` before the marked part, `release.sh`'s other build flags
or what `sign.sh` changes at signing (the script's header lists them):
raise the version by hand for those.

When any of these changes, raise `version` (x.y.z, compared field by field
as numbers) and set `inputs` to the new digest; the version may also be
raised by hand at any time (for a new toolchain or signature, which the
digest does not see), and is never lowered or reused.

`profile-expires` is the UTC day on which the extension's provisioning
profile ends: the profile with which the current `version` was first
released, since an installed copy keeps that profile for as long as its
version stands. The releaser writes it with the new `version`, before the
tag, since the forms that sign read it from the tag's commit and pass it to
`sign.sh`, and the date may not change later without a new version. It is
the first ten characters of the `ExpirationDate` of the extension profile
the release will be signed with: decode the profile with `security cms -D
-i <profile>`, as `sign.sh` does, and read that key from the property list
it prints. A recorded day later than the profile's end is refused by
`sign.sh` (`--extension-profile-not-before`); an earlier one is accepted.
The line `profile for <TEAM>.me.netwalk.garim.camera-extension valid until
<timestamp>` that `sign.sh` prints when it signs confirms the date. It is
checked for its shape only, and it does not enter the digest.

`scripts/tests/extension-version-test.sh` fails when the digest is not the
file's, and, against `GARIM_EXTENSION_BASE` (a git revision, the pull
request's base in CI, where the test fails without one), when `inputs` changed and
`version` did not, when `profile-expires` changed and `version` did not
(a base of the older two-line form, without the date, is exempt), or
`version` went down. `release.sh` refuses to build when the digest is not
the file's.

| | host short | host `CFBundleVersion` | extension short | extension `CFBundleVersion` |
| --- | --- | --- | --- | --- |
| release form (`GARIM_RELEASE` ON, `release.sh`) | workspace version | workspace version | extension's version | extension's version |
| development form (`build.sh`) | workspace version | build number | extension's version | build number |

`check-bundle.sh --extension-version <VERSION file>` holds the extension's
strings to that file (`--release` requires it); without it they are not
compared, and a note says so.

## The host bundle

Beside the tool bundle above, the CMake target `GarimHostBundle` assembles
the host's bundle in ADR-0019's layout: the cargo-built host as
`Contents/MacOS/Garim`, the ONNX Runtime library in `Contents/Frameworks`,
the YuNet model in `Contents/Resources/models/yunet`, the face-landmark
model in `Contents/Resources/models/face_landmarks_detector`, the two
person-segmentation models in
`Contents/Resources/models/selfie_segmenter_landscape` and
`Contents/Resources/models/selfie_multiclass`, the licence files,
each model's `MODEL_CARD.md` and its `NOTICE` where the model has one, in
`Contents/Resources/licenses`, this camera extension in
`Contents/Library/SystemExtensions`, and the launch agent that starts Garim
when a reader opens Garim Camera (ADR-0012 item 2),
`Contents/Library/LaunchAgents/me.netwalk.garim.camera-start.plist` (from
`HostApp/`; nothing registers it yet). The bundle's icon is
`Contents/Resources/Garim.icns`, the app icon (`assets/icon/`, see its
`SOURCES.md`), named by `CFBundleIconFile`. It is assembled unsigned. The
host bundle is what a release installs at `/Applications/Garim.app` (see
"Release"). The tool bundle of `scripts/build.sh` is a development tool
that shares the host bundle's identifier and the extension's identifier,
so the two are never both installed for use. The target is not part of
`scripts/build.sh`. `sign.sh` signs the host bundle only with `--host` as
the first argument (see "Sign and notarise").

Replacing one installed bundle with the other is done by moving the
installed one out of `/Applications` first and copying the new one into
the empty place. What was observed on macOS 26.6.2 (2026-12-08): three
times an installed bundle was moved out of its place under
`/Applications` and another bundle with the same identifiers copied into
the empty place (the tool bundle once, the host bundle twice); each time
the camera extension stayed "activated enabled", and the next launch
replaced it through the activation request. Copying over an installed
bundle in place was refused by macOS ("Operation not permitted").

```sh
scripts/build.sh [build number]          # builds the tool bundle and configures build/
cmake -S . -B build -DGARIM_HOST_EXECUTABLE=<path to garim-app> \
    -DGARIM_ONNXRUNTIME_DIR=<directory with libonnxruntime.dylib, LICENSE, ThirdPartyNotices.txt>
xcodebuild -project build/GarimCamera.xcodeproj -target GarimHostBundle -configuration Release \
    CODE_SIGNING_ALLOWED=NO SWIFT_TREAT_WARNINGS_AS_ERRORS=YES GCC_TREAT_WARNINGS_AS_ERRORS=YES build
scripts/check-bundle.sh build/HostBundle/Garim.app --manifest ../../models/MANIFEST.toml \
    --workspace-manifest ../../Cargo.toml --extension-version CameraExtension/VERSION --i18n ../../i18n \
    --not-running ../../assets/not-running/not-running.png
scripts/tests/check-bundle-layout-test.sh     # the check's own tests, on synthetic bundles,
scripts/tests/check-bundle-identity-test.sh   # in three parts (their fixture:
scripts/tests/check-bundle-contents-test.sh   # check-bundle-fixture.sh)
```

The bundle lands in `build/HostBundle/Garim.app`. `bundle-host.sh` copies,
and writes only the camera usage description and the extension's (below); it prints each
input's path and SHA-256. Its required `--agent <plist>` names that property
list, which CMake passes and `check-bundle.sh`'s rule `agent` checks. `check-bundle.sh` prints one
line per violation and exits 1. Its rule `attributes` fails any file,
directory or link of the bundle that carries `com.apple.quarantine` or
`com.apple.metadata:kMDItemWhereFroms`, the marks of a downloaded file
(it reads the attributes' names, never a value). A fresh build directory is configured by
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

It carries the line `Copyright © 2026 Netwalk Studio. GPL-3.0-or-later.`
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
licence) with a single year. The holder it names is Netwalk Studio, the
maintainer's own brand, by the maintainer's decision of 2026-12-09; one
named holder is also what Rectangle's and LuLu's lines above have.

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
English text) and in one `Contents/Resources/<tag>.lproj/InfoPlist.strings`
per directory of `i18n/`, as `scripts/languages.sh` lists them. The folder
is named by the directory's tag unchanged, which is Apple's form for a
localisation folder (BCP 47 with hyphens: `pt-BR`, `zh-Hans`, `zh-Hant`);
`languages.sh` accepts a language, an optional script and an optional
region in that letter case, requires `en` and a `macos.ftl` in every
directory, and refuses a link, a plain file or a hidden directory directly
under `i18n/`, so a language added without its `macos.ftl` fails the
assembly. The text comes from
`i18n/<language>/macos.ftl`; `bundle-host.sh` reads it with
`scripts/usage-string.sh`, which accepts only comment lines, blank lines
and the one message on one line, and fails the assembly on anything else.
It also refuses a text holding `{`, `}`, a control character, a bidi
control (U+202A-202E, U+2066-2069) or a zero-width space (U+200B): a guard
against the known reordering trick and against accidents, not a filter for
every invisible character; the wording itself is read by people before it
is merged. `check-bundle.sh` requires exactly this key, `en.lproj`, the
plist's text equal to the English one, every `.lproj` in the one form, and,
with `--i18n`, exactly the set of folders `languages.sh` lists. Two limits:

- That the permission prompt shows a language's text on a system in that
  language is not proven without a real prompt. What is tested is
  CoreFoundation's choice on this bundle for a few preferences: `ko.lproj`
  for `ko-KR` and `ko`, `en.lproj` for `en-US` and for a language the
  bundle does not carry, `de.lproj` for `de-DE` and `de-AT`. Measured once
  on macOS 26 for tags planned for `i18n/`: `pt-PT` and `pt` give
  `pt-BR`; `zh-CN`, `zh-SG` and `zh` give `zh-Hans`; `zh-TW`, `zh-HK` and
  `zh-MO` give `zh-Hant`.
- The prompt, and the text macOS draws for the app (the application menu,
  the open panel, alerts' buttons) and the app's language list in System
  Settings, follow macOS's own choice among the bundle's folders over the
  user's ordered languages (or the app's language set in System Settings),
  not Garim's own language setting and not the language Garim's window
  chooses. Nothing in Garim's code chooses among the folders, and nothing
  is to be added for it; so a language added to `i18n/` also turns that
  system text into that language on a system in it.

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
scripts/sign.sh [--keychain <file>] build/Release/Garim.app <app profile> <extension profile>
scripts/notarize.sh build/Release/Garim.app <notarytool keychain profile> [--keychain <file>]
```

`--keychain <file>` names a keychain file other than the login keychain
(the signing job's own). `sign.sh` and `notarize.sh` take it only by its
absolute path and refuse a relative one; `sign.sh` finds the identity and
signs from it, `notarize.sh` reads the notary profile from it. Without
it the user's keychain search list is used. `notarize.sh` waits for the
notary service at most 30 minutes, fails when the result is not
`Accepted`, prints the submission's identifier as `<SUBMISSION>`, and
requires Gatekeeper's assessment to say `source=Notarized Developer ID`.
An identity that is in the keychain but not valid (its chain lacks the
Developer ID intermediate certificate, or it has expired) is named so.

`sign.sh` takes the one "Developer ID Application" identity in the keychain
and reads the team identifier from it; the profiles are Developer ID
profiles for `me.netwalk.garim` and `me.netwalk.garim.camera-extension`. It
writes the team prefix into the entitlements (in a temporary directory) and
into the embedded extension's `CMIOExtensionMachServiceName`, then signs the
extension and the app with the hardened runtime and a secure timestamp and
checks the result. Identity strings are printed as `<TEAM>` and `<NAME>`.
Given three arguments, `sign.sh` signs the tool bundle above and refuses a
bundle that holds the runtime library or the models.

The host bundle is signed with `--host` before the bundle:

```sh
scripts/sign.sh --host [--keychain <file>] [--extension-profile-not-before <YYYY-MM-DD>] build/HostBundle/Garim.app <app profile> <extension profile> [--minimum report]
```

`--extension-profile-not-before` takes the `profile-expires` of
`CameraExtension/VERSION` (`release.sh` passes it) and refuses an extension
profile that ends on an earlier day.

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

## Release (maintainer's Mac)

The tag `v<version>` is pushed, and so public, before the image is
published, and it is never moved. The release workflow,
`.github/workflows/release.yml`, runs on that tag's push, and can also be
run by hand (`workflow_dispatch`): a manual run is the off-the-tag form
below unless it is started on the tag's ref, where HEAD is at the tag and
the image gets the at-the-tag unsigned name (it publishes nothing, and
`fetch-licence-page.sh` still takes the page only from the tag's push). Its
job "macOS disk image (unsigned)", which sits in no matrix, checks the
commit out without changing `ref:` or the fetch refspec (the script needs
the tag `refs/tags/v<version>` in its clone); on a tag push only, a guard
step refuses a tag whose version is not the workspace's. The job renders
the licence page outside the checkout (`$RUNNER_TEMP`), builds the
unsigned image from it, and uploads the page as the artifact
"third-party-licenses" and the image as the artifact
"garim-macos-arm64-unsigned-dmg"; `fetch-licence-page.sh` finds the job
and the page's artifact by those names, so a rename in the workflow breaks
it. The workflow's jobs `publish`, `sign` and `attach` run only on a
tag's push, never on a manual run. `publish` needs `macos-dmg`,
`windows-setup` and `release-files`, and makes the draft release with
generated notes, holding no file; when one of the three failed, timed
out or was cancelled, no draft is made. `attach` needs `publish`, `sign`,
`windows-setup` and `release-files`. It downloads the signed macOS
artifact ("garim-macos-arm64-signed") and the Windows artifact
("archive-windows-x64") by name into one directory and, while the draft
is still empty, checks the files with `scripts/check-draft.sh` (exactly
the release's files, each `.sha256` right, the Setup the one
`windows-setup` hashed). It then attaches the four signed macOS files
(the signed image, the update zip and their two `.sha256` files) and the
x64 Setup with its `.sha256` in one `gh release upload`, never with
`--clobber`, and fails unless the draft read back holds every one of
them. The signed update manifest (`garim-update.txt`) is attached later
by the workflow `sign-update.yml`, started by hand on the tag with the
inputs `zip_sha256` and `setup_x64_sha256`; it signs one manifest with a
table for each target of `scripts/release-targets`. The page and the
unsigned image are never attached; the Linux archives are built as
checks and not attached, and an ARM64 Setup is not built by this
workflow (CI's installer job builds and tests it). What the draft must
hold before it is published is checked as `docs/release.md` says ("Check
the draft before publishing").

The signed image is made within 90 days of the tag's push, the default
time GitHub keeps a run's artifacts. After that the page is gone, and the
run cannot be repeated: GitHub re-runs a workflow run only up to 30 days
after it first ran (github/docs
`content/actions/how-tos/manage-workflow-runs/re-run-workflows-and-jobs.md`
L4 at aa63ff5b39f345f56e80e018bbae6b6e668db174), and a manual run is not
the push of the tag that `fetch-licence-page.sh` requires. A later signed
image is a new version. The signed image is made here:

1. Make a fresh clone and check out the tag `v<x.y.z>` (the releaser's
   step: `release.sh` refuses changes, untracked files, paths marked
   skip-worktree or assume-unchanged, and any path hidden by an ignore
   rule other than the build directories `target/` and
   `platform/macos/build/`. It tolerates those two; of them only
   `target/` is reused, where `scripts/fetch_onnxruntime.py` keeps the
   pinned ONNX Runtime, checked against its SHA-256. The build itself
   configures fresh directories under its own work directory).
2. Unset the Cargo and Rust variables that `check_rust_environment` in
   `release.sh` names (every `CARGO_*`, `__CARGO_*` and `RUSTC*` variable,
   `RUSTFLAGS`, `RUSTDOCFLAGS`, `RUSTUP_TOOLCHAIN` and
   `MACOSX_DEPLOYMENT_TARGET`, except `CARGO_HOME`, `RUSTUP_HOME`,
   `CARGO_TERM_*` and `CARGO_NET_RETRY`); `release.sh` refuses to start
   while one is set, and names it. C toolchain variables (`CC`, `CFLAGS`,
   `SDKROOT`, `DEVELOPER_DIR` and the like) are not checked: keeping them
   unset is the releaser's part. `release.sh` prints the active Rust
   toolchain (`rustup show active-toolchain`), which a directory override
   would change from the one `rust-toolchain.toml` names.
3. `scripts/release.sh --app-profile <file> --extension-profile <file>
   --notary-profile <name> [--keychain <file>] --out <dir>`
   (`--keychain` as for `sign.sh` above; `release.sh` resolves the path it
   is given, links included, refuses it inside the checkout and passes the
   resolved path on to the identity's look, `sign.sh`, both `notarize.sh`
   runs and the image's signing). Read its line "Cargo
   configuration outside the checkout that cargo reads": a file it names
   (in `CARGO_HOME` or a directory above the clone) changes the build, and
   is moved away before a release unless it is meant to.

Building and signing can also be two runs, so that the run that holds the
signing key builds nothing. `release.sh` has four forms:

| Form | Command line | Builds | Signs | Leaves in `--out` |
| --- | --- | --- | --- | --- |
| A | `--unsigned --third-party-licences <file> --out <dir>` | yes | no | the unsigned image |
| B | `--unsigned --for-signing --third-party-licences <file> --out <dir>` | yes | no | the unsigned image and `Garim-<version>-macos-arm64-unsigned-bundle.zip` (off the tag `…-unsigned-bundle-<first 12 of the commit>.zip`) |
| C | `--sign-bundle <archive> --bundle-sha256 <hex> --app-profile <file> --extension-profile <file> --notary-profile <name> [--keychain <file>] --out <dir>` | no | yes | what D leaves |
| D | `--app-profile <file> --extension-profile <file> --notary-profile <name> [--keychain <file>] --out <dir>` | yes | yes | the signed image, the update file and their two `.sha256` files |

A, B and D refuse to start, before anything is built, when the
`profile-expires` of `CameraExtension/VERSION` is less than five years
after today's UTC day (`date -u`): the extension's version is then raised
with a new profile and its end date. C builds nothing and does not make
this check. C and D pass the recorded day to `sign.sh` as
`--extension-profile-not-before`, which refuses, before anything is
signed, an extension profile that ends on an earlier day (a recorded date
beyond the profile in use).

B refuses ignored paths and the Cargo and Rust variables as D does, packs
the checked, unsigned bundle with `ditto -c -k --keepParent --norsrc
--noextattr --noqtn`, and prints the archive's name, size and SHA-256
after the image's. C takes such an archive and the SHA-256 B printed: it
refuses what D refuses of the checkout, the tag and `--out`, copies the
archive into its work directory, requires the copy's SHA-256 to be the one
given, only then looks for the identity, unpacks the copy (refusing an
entry outside `Garim.app`, an entry that is not a plain file or directory
(a link among them), AppleDouble or `__MACOSX` entries, a quarantine
attribute and a bundle already signed), and from there runs as D does: the
developer team, the check, signing, the update file and the image. An
archive file that itself carries `com.apple.quarantine` (as one downloaded
with a browser does) is refused: measured on macOS 26.6.2 on 2026-12-16, the
copy keeps the attribute even with `cp -X`, and `ditto -x` puts it on
every file it unpacks. It
signs, on this Mac, a bundle whose origin the caller vouches for: the hash
only shows the file was not damaged on the way; what ties a bundle to a
build is the hash the BUILD job published. Its stderr says so first and
last. D, the one-run form, packs and unpacks the bundle between building
and signing, as B packs and C unpacks, so the bundle signed is the
unpacked archive's in every signed form; it leaves no archive in `--out`.

`release.sh` refuses a HEAD that is not the commit of the tag
`v<workspace version>`, and 0.0.0. It takes the licence page from the
release workflow's run of the tag's push (`fetch-licence-page.sh`: the run
chosen by the tag's commit and ref, and only if its macOS job succeeded).
It builds in a temporary directory of its own; the bundle's `SOURCE.txt`
names this repository and the tag (GPL-3.0 section 6). It checks the
built bundle with `check-bundle.sh --release` (`--release` is passed at
the tag only), given the repository's `i18n` directory so that the
extension's usage text must be the fluent text (the directory is given in
every form, signed or not), and packs and unpacks it (above). Into the
unpacked bundle it writes the signing identity's team, in the host's
`Info.plist` as `GarimDeveloperTeam` (`lib-update-entry.sh`): an installed
Garim builds from that entry the requirement an update must satisfy
(ADR-0029), and a bundle without it never updates itself. It checks that
bundle again with `--developer-team required` (the developer team is the
signed forms' alone), signs it, notarises and staples the app, and makes the update file
`Garim-<version>-macos-arm64.zip` from the stapled app with
`ditto -c -k --keepParent` (refused if the app carries
`com.apple.quarantine`, which `ditto` would keep in the zip). It unpacks
the zip again, checks that it holds `Garim.app` alone, and checks the
unpacked app as an installed Garim would: its entry is the signing team
and `codesign --verify --deep --strict --test-requirement` with the
requirement built from it passes. It makes
`Garim-<version>-macos-arm64.dmg` (`make-dmg.sh`: the app and a link to
`/Applications`, volume "Garim <version>"), signs, notarises and staples
the image, then mounts it read-only and checks the app inside again, with
the same requirement. It prints, for the image and then for the zip, the
file's name, size and SHA-256, then the two checksum files' names, and
writes `<file>.sha256` beside each: one line in the format of
`shasum -a 256`, so that `shasum -a 256 -c <file>.sha256` in the
directory that holds both verifies the file. The unsigned images get
no checksum file, no update file and no `GarimDeveloperTeam`.
`sign.sh --host` does not write the entry, so a bundle signed by hand
for trying or measuring does not update itself.

`--unsigned --third-party-licences <file>` (CI's form, given the page CI
rendered in the same job) runs the same script without signing,
notarising or stapling, and its images are named so they cannot pass for
the release: at the tag `Garim-<version>-macos-arm64-unsigned.dmg`, with
the same checks and the same `SOURCE.txt` as a release; off the tag (a
manual run of the release workflow started on a ref other than the tag's,
or a local try) `Garim-<version>-macos-arm64-unsigned-<first 12
of the commit>.dmg`, whose `SOURCE.txt` names HEAD's full commit id. That
form passes `check-bundle.sh` only without `--release`, so off the tag
the check runs without it and `release.sh` itself requires the licence
page, `SOURCE.txt` and the version as `CFBundleVersion`; stderr says
"not at tag v<version>: this image is not a release" first and last. Both
unsigned volumes are named "Garim <version> unsigned".

Why one script for both, and an unsigned image off the tag: the release
workflow's run of a tag's push runs, without signing, the steps a release
runs, and a manual run of it on another ref (or a local try) makes an
image that says it is not one. Precedents: Zed's `script/bundle-mac` (L144-320 at 27836118)
builds the same bundle and image without credentials, says which are
missing, signs the app ad hoc and skips the image's signing and
notarisation; Tauri's bundler
(`crates/tauri-bundler/src/bundle/macos/app.rs` L115-132 at
4d6afebc6b90d1390b136d32b4a527ef019593e4) skips signing with `--no-sign`
on the same bundling path, with a warning. ripgrep's release workflow
(`.github/workflows/release.yml` at
3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f) runs on a tag push, or by hand
with a version input (L8-13), and checks the tag's version against
`Cargo.toml` only on the tag push (L36-42). Garim's signed path always
requires HEAD at the tag `v<workspace version>`; its unsigned path off the
tag is the counterpart of ripgrep's manual run, and says in its file name
and its last line that it is not a release; the workflow's guard step
refuses a pushed tag whose version is not the workspace's, as ripgrep's
check does.

Why the signed form refuses inherited Cargo and Rust variables: Zed's `script/bundle-mac`
(L110-117 at 27836118) passes its own `--config .cargo/bundle-config.toml`
and leaves the environment as it is; cargo-dist
(`cargo-dist/src/build/cargo.rs` L73-104 at
96b686daf95ec7cefa58e1a4a83d3772ccbe4f91) reads `RUSTFLAGS` and appends
its own; ripgrep's workflow sets none. All three build on fresh CI runners,
where the environment is the workflow's. Garim's signed build runs on a
developer's Mac, whose shell can carry flags from other work, so it
refuses them rather than inherit them, and names the Cargo configuration
files cargo would read from outside the checkout.

Nothing is published by these scripts. The signed image, the zip and
their two `.sha256` files, the four files `release.sh` wrote, are
uploaded together, and nothing else of this script's, to the draft
release only after the
image's app, installed on this Mac, has run with its detector running
and frames sent and no unexplained warning in its log; the release is
published only after the covered picture has been seen with a person in
view. The signed update manifest, which names the zip's file, size and
SHA-256, is not made here: a separate workflow, started by hand on the
tag's ref once the zip is on the draft, signs it, as ADR-0029 section 4
decides. The release's notes link the tag's source, the
directions GPL-3.0 section 6(d) asks for next to the object code; ONNX
Runtime's source is named in `THIRD_PARTY.md`.

The checksum is not a signature: it tells a damaged download, not where
a file came from; the image's Developer ID signature, which Apple
notarised, does that. A run that fails while it moves its outputs into
`--out` takes back each one that is still the file it built, and says so
("removed <file> from --out: the run did not finish"); a file it names as
not the file this run built, or as one it could not read or remove, is
not uploaded and is deleted before the next run, which refuses to start
while one of its output names is in `--out`. A checksum file is never
written by hand.

Two builds of one version carry one `CFBundleVersion` and do not replace
each other on a Mac, so a fix is always a new version; a fix of the camera
extension is a new extension version (see "The extension's own version").

To install an image's app, the installed `/Applications/Garim.app` is
moved out first, and the new one is copied into the empty place; it is
never copied over an installed bundle:

```sh
hdiutil attach -readonly -nobrowse -noautoopen -mountpoint <empty dir> <image>
mkdir <dir outside /Applications> && mv /Applications/Garim.app <that dir>/
ditto <empty dir>/Garim.app /Applications/Garim.app
hdiutil detach <empty dir>
```

## Install and remove

Activation works only for an app in `/Applications`. An installed
`Garim.app` is moved out first; the new one is never copied over it:

```sh
mkdir <dir outside /Applications> && mv /Applications/Garim.app <that dir>/   # if one is installed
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
