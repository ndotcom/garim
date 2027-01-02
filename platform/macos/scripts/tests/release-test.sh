#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for release.sh on fixture repositories, with stand-ins only.
#
# Each fixture repository holds a Cargo.toml at its version, a
# models/MANIFEST.toml, a scripts/fetch_onnxruntime.py, a small camera
# extension tree (the inputs extension-inputs.sh reads, and a VERSION file
# at 1.0.0 with their digest), and real copies of release.sh, notarize.sh,
# make-dmg.sh, lib-identity.sh, workspace-version.sh, extension-version.sh,
# extension-inputs.sh and fetch-licence-page.sh, beside recording stand-ins for sign.sh and
# check-bundle.sh (two repositories have the real check-bundle.sh instead).
# It is committed and tagged as the case needs.
#
# First on PATH are stand-ins for security, codesign, xcrun, spctl, hdiutil
# (an image is a tar of the -srcfolder; attaching unpacks it), cargo,
# python3, cmake, xcodebuild (which copies a small fixture Garim.app that
# the real check-bundle.sh accepts, gives the host the workspace version and
# the extension the version of the repository's VERSION file, and
# writes the licence page and SOURCE.txt from cmake's arguments) and gh
# (one run whose artifact is a fixture page), and date, which answers
# `date -u +%Y-%m-%d` with $STUB_TODAY (2026-01-01 unless a case sets it) and
# fails on any other arguments, so that no case reads the clock. Every
# stand-in records its arguments with printf %q. HOME is a fixture directory
# that holds the profiles.
# Nothing is built, signed, notarised or fetched.
#
# usage: scripts/tests/release-test.sh     (macOS with git and the command-line tools)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

# shellcheck disable=SC2016 # the stand-ins' bodies are text, expanded when they run
set -euo pipefail

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/release-test.XXXXXX")" && pwd -P)
cleanup() {
    local final=$?
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
# report <case> <ok 0|1> [detail]
report() {
    if (($2)); then
        echo "ok   $1"
    else
        echo "FAIL $1${3:+ ($3)}"
        [[ -z ${output:-} ]] || while IFS= read -r line; do printf '     | %s\n' "$line"; done <<<"$output"
        failures=$((failures + 1))
    fi
}

fixture_identity=0123456789ABCDEF0123456789ABCDEF01234567
fixture_team=ABCDE12345
url_line=$(grep '^REPOSITORY_URL=' "$scripts/check-bundle.sh")
url=${url_line#REPOSITORY_URL=}
page_mark=$(sed -n "s/^PAGE_MARK='\(.*\)'$/\1/p" "$scripts/check-bundle.sh")
mkdir -p "$tmp/stubs" "$tmp/state" "$tmp/rtmp" "$tmp/logs" "$tmp/home/profiles" "$tmp/page" \
    "$tmp/runtime/osx-arm64" "$tmp/repo2"
printf 'PROFILE CONTENT app\n' >"$tmp/home/profiles/app.provisionprofile"
printf 'PROFILE CONTENT extension\n' >"$tmp/home/profiles/extension.provisionprofile"
page=$tmp/page/THIRD_PARTY_LICENSES.html
printf '<html><body><p>%s</p></body></html>\n' "$page_mark" >"$page"
cp "$page" "$tmp/repo2/THIRD_PARTY_LICENSES.html"

# ---- a Garim.app the real check-bundle.sh accepts at version 0.1.0 ---------
# (the smallest of check-bundle-fixture.sh's good bundle: no page and no
# SOURCE.txt, which the xcodebuild stand-in adds)

bin=$tmp/bin
mkdir "$bin"
echo 'int main(void) { return 0; }' >"$bin/main.c"
echo 'int fixture_function(void) { return 1; }' >"$bin/lib.c"
xcrun clang -arch arm64 -mmacosx-version-min=13.0 "$bin/main.c" -o "$bin/main"
xcrun clang -arch arm64 -mmacosx-version-min=13.0 -dynamiclib -install_name @rpath/libonnxruntime.1.dylib \
    "$bin/lib.c" -o "$bin/runtime"
extension_name=me.netwalk.garim.camera-extension
# The "not running" picture's stand-in: the 26 bytes check-bundle.sh reads
# (the PNG signature and a header of 1280x720, 8 bits, colour type 2), for
# printf. The fixture app's extension and the fixture repositories carry the
# same bytes, since release.sh has them compared (--not-running).
picture_bytes='\211PNG\r\n\032\n\000\000\000\rIHDR\000\000\005\000\000\000\002\320\010\002'
fixture_app=$tmp/fixture/Garim.app
contents=$fixture_app/Contents
ext=$contents/Library/SystemExtensions/$extension_name.systemextension
mkdir -p "$contents/MacOS" "$contents/Frameworks" "$ext/Contents/MacOS" \
    "$contents/Resources/models/yunet" "$contents/Resources/models/face_landmarks_detector" \
    "$contents/Resources/models/selfie_segmenter_landscape" "$contents/Resources/models/selfie_multiclass"
# write_plist <file> <identifier> <executable>
write_plist() {
    plutil -create xml1 "$1"
    plutil -insert CFBundleIdentifier -string "$2" "$1"
    plutil -insert CFBundleExecutable -string "$3" "$1"
    plutil -insert CFBundleName -string Garim "$1"
    plutil -insert CFBundlePackageType -string APPL "$1"
    plutil -insert CFBundleShortVersionString -string 0.1.0 "$1"
    plutil -insert CFBundleVersion -string 0.1.0 "$1"
    plutil -insert LSMinimumSystemVersion -string 13.0 "$1"
}
write_plist "$contents/Info.plist" me.netwalk.garim Garim
plutil -insert LSApplicationCategoryType -string public.app-category.video "$contents/Info.plist"
plutil -insert NSHumanReadableCopyright -string 'Fixture copyright line.' "$contents/Info.plist"
plutil -insert NSCameraUsageDescription -string 'Fixture camera text.' "$contents/Info.plist"
# The app icon the check requires: named by CFBundleIconFile, not empty.
plutil -insert CFBundleIconFile -string Garim "$contents/Info.plist"
mkdir -p "$contents/Resources"
echo 'not an icon: a fixture for release-test.sh' >"$contents/Resources/Garim.icns"
write_plist "$ext/Contents/Info.plist" "$extension_name" "$extension_name"
# The extension's own version, the fixture repositories' VERSION file's.
plutil -replace CFBundleShortVersionString -string 1.0.0 "$ext/Contents/Info.plist"
plutil -replace CFBundleVersion -string 1.0.0 "$ext/Contents/Info.plist"
plutil -insert NSSystemExtensionUsageDescription -string 'Fixture extension text.' "$ext/Contents/Info.plist"
# The picture the check's rule `not-running` requires, the fixture
# repositories' bytes.
mkdir -p "$ext/Contents/Resources"
# shellcheck disable=SC2059 # the picture's bytes are printf's format
printf "$picture_bytes" >"$ext/Contents/Resources/not-running.png"
cp "$bin/main" "$contents/MacOS/Garim"
cp "$bin/main" "$ext/Contents/MacOS/$extension_name"
cp "$bin/runtime" "$contents/Frameworks/libonnxruntime.dylib"
# The launch agent the check's rule `agent` requires: the repository's own file.
mkdir "$contents/Library/LaunchAgents"
cp "$scripts/../HostApp/me.netwalk.garim.camera-start.plist" "$contents/Library/LaunchAgents/"
mkdir "$contents/Resources/en.lproj" "$contents/Resources/ko.lproj"
echo '"NSCameraUsageDescription" = "Fixture camera text.";' >"$contents/Resources/en.lproj/InfoPlist.strings"
echo '"NSCameraUsageDescription" = "Fixture camera text, Korean.";' >"$contents/Resources/ko.lproj/InfoPlist.strings"
printf 'not a model\n' >"$contents/Resources/models/yunet/fixture.onnx"
printf 'not a landmark model\n' >"$contents/Resources/models/face_landmarks_detector/landmarks.onnx"
printf 'not a segmentation model\n' >"$contents/Resources/models/selfie_segmenter_landscape/segmenter.onnx"
printf 'not a multiclass segmentation model\n' >"$contents/Resources/models/selfie_multiclass/multiclass.onnx"
for f in LICENSE THIRD_PARTY.md models/yunet/LICENSE models/face_landmarks_detector/LICENSE \
    models/yunet/MODEL_CARD.md models/face_landmarks_detector/MODEL_CARD.md \
    models/selfie_segmenter_landscape/LICENSE models/selfie_segmenter_landscape/MODEL_CARD.md \
    models/selfie_multiclass/LICENSE models/selfie_multiclass/MODEL_CARD.md \
    assets/fonts/pretendard/OFL.txt assets/covers/emoji/LICENSE assets/covers/emoji/LICENSE-2.0.txt \
    assets/covers/health-mask/LICENSE assets/covers/health-mask/LICENSE-2.0.txt assets/icons/LICENSE \
    onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt; do
    mkdir -p "$(dirname "$contents/Resources/licenses/$f")"
    echo "fixture stand-in for $f" >"$contents/Resources/licenses/$f"
done
manifest_text="[[model]]
name    = \"yunet\"
file    = \"fixture.onnx\"
sha256  = \"$(shasum -a 256 <"$contents/Resources/models/yunet/fixture.onnx" | cut -c1-64)\"

[[model]]
name    = \"face_landmarks_detector\"
file    = \"landmarks.onnx\"
sha256  = \"$(shasum -a 256 <"$contents/Resources/models/face_landmarks_detector/landmarks.onnx" | cut -c1-64)\"

[[model]]
name    = \"selfie_segmenter_landscape\"
file    = \"segmenter.onnx\"
sha256  = \"$(shasum -a 256 <"$contents/Resources/models/selfie_segmenter_landscape/segmenter.onnx" | cut -c1-64)\"

[[model]]
name    = \"selfie_multiclass\"
file    = \"multiclass.onnx\"
sha256  = \"$(shasum -a 256 <"$contents/Resources/models/selfie_multiclass/multiclass.onnx" | cut -c1-64)\""

# ---- stand-ins -----------------------------------------------------------------

# Each records "<name> <arguments, %q>" in $STUB_LOG and how many files
# --out held at that moment in $STUB_SIDE.
record='{ printf "%s" "${0##*/}"; printf " %q" "$@"; echo; } >>"$STUB_LOG"
echo "out=$(ls -A "$STUB_OUT" | wc -l | tr -d " ")" >>"$STUB_SIDE"'
stub() {
    printf '#!/bin/bash\n# release-test.sh'"'"'s stand-in for %s.\n%s\n%s\n' "$1" "$record" "$2" >"$tmp/stubs/$1"
    chmod +x "$tmp/stubs/$1"
}
# security answers find-identity with or without a keychain file after its
# arguments; the look without -v lists nothing.
stub security 'if [[ ($# -eq 4 || $# -eq 5) && "$1 $2 $3 $4" == "find-identity -v -p codesigning" ]]; then
    for ((i = 0; i < ${STUB_IDENTITIES:-1}; i++)); do
        printf "  %d) %s \"Developer ID Application: Example Name (%s)\"\n" $((i + 1)) "$STUB_IDENTITY" "$STUB_TEAM"
    done
elif [[ ($# -eq 3 || $# -eq 4) && "$1 $2 $3" == "find-identity -p codesigning" ]]; then
    echo "     0 identities found"
else exit 1; fi'
# The codesign stand-in prints what the real one prints on signing and
# verifying: the identity's name and hash (release.sh must redact them).
stub codesign 'case $1 in
-d)
    echo "Authority=Developer ID Application: Example Name ($STUB_TEAM)" >&2
    echo "TeamIdentifier=$STUB_TEAM" >&2
    ;;
--sign) echo "${!#}: signed by Developer ID Application: Example Name ($STUB_TEAM) $STUB_IDENTITY" >&2 ;;
--verify)
    echo "${!#}: valid on disk, Developer ID Application: Example Name ($STUB_TEAM)" >&2
    # A requirement test fails for a path through the directory named.
    if [[ -n $STUB_REQUIREMENT_FAILS_ON && $* == *--test-requirement=* && ${!#} == */"$STUB_REQUIREMENT_FAILS_ON"/* ]]; then
        echo "${!#}: test-requirement: code failed to satisfy specified code requirement(s)" >&2
        exit 3
    fi
    ;;
esac'
stub xcrun 'case "$1 $2" in
"notarytool submit") printf "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>id</key><string>fixture-id</string><key>status</key><string>%s</string></dict></plist>\n" "${STUB_NOTARY_STATUS:-Accepted}" ;;
"notarytool log") echo "fixture notarisation log" ;;
"stapler staple")
    # A mark in a stapled app, so that a test can see what was zipped after it.
    [[ $3 != *.app ]] || touch "$3/Contents/fixture-stapled" ;;
"stapler validate") ;;
*) exit 1 ;;
esac'
# spctl answers as for a notarised file, naming its origin (redacted).
stub spctl 'printf "%s: accepted\nsource=Notarized Developer ID\norigin=Developer ID Application: Example Name (%s)\n" "${!#}" "$STUB_TEAM" >&2'
# rustup answers as a directory override would, naming a path under HOME.
stub rustup '[[ $* == "show active-toolchain" ]] || exit 1
echo "stable-aarch64-apple-darwin (overridden by $HOME/elsewhere)"'
stub cargo ':'
stub date '[[ ${STUB_FAILS:-} != date && $# -eq 2 && $1 == -u && $2 == +%Y-%m-%d ]] || exit 1
echo "$STUB_TODAY"'
stub python3 '[[ ${STUB_FAILS:-} != python3 ]] || exit 1
echo "$STUB_RUNTIME/libonnxruntime.dylib"'
stub cmake '[[ ${STUB_FAILS:-} != cmake ]] || exit 1
for ((i = 1; i < $#; i++)); do [[ ${!i} != -B ]] || { j=$((i + 1)); build=${!j}; }; done
mkdir -p "$build"
printf "%s\n" "$@" >"$build/cmake-args"'
# The xcodebuild stand-in copies the fixture bundle, gives the host's plist
# the workspace version of the repository cmake was pointed at and the
# extension's the version of its VERSION file (as Config/Version.cmake does
# with GARIM_RELEASE ON; the workspace version instead when
# $STUB_EXTENSION_AS_HOST is set; CFBundleVersion $STUB_BUILD_NUMBER when
# set), and writes the page and SOURCE.txt cmake was given; with
# $STUB_BUILD_XATTR it gives one file of the bundle an attribute of that name.
stub xcodebuild 'while [[ $# -gt 0 ]]; do [[ $1 != -project ]] || project=$2; shift; done
build=$(dirname "$project")
app=$build/HostBundle/Garim.app
mkdir -p "$build/HostBundle"
cp -R "$FIXTURE_APP" "$app"
licenses=$app/Contents/Resources/licenses
page=$(sed -n "s/^-DGARIM_THIRD_PARTY_LICENCES=//p" "$build/cmake-args")
source=$(sed -n "s/^-DGARIM_SOURCE=//p" "$build/cmake-args")
macos=$(grep -A1 "^-S$" "$build/cmake-args" | tail -1)
version=$("$macos/scripts/workspace-version.sh" "$macos/../../Cargo.toml")
extension_version=$("$macos/scripts/extension-version.sh" "$macos/CameraExtension/VERSION")
[[ -z ${STUB_EXTENSION_AS_HOST:-} ]] || extension_version=$version
plutil -replace CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -replace CFBundleVersion -string "${STUB_BUILD_NUMBER:-$version}" "$app/Contents/Info.plist"
for plist in "$app/Contents/Library/SystemExtensions/"*/Contents/Info.plist; do
    plutil -replace CFBundleShortVersionString -string "$extension_version" "$plist"
    plutil -replace CFBundleVersion -string "${STUB_BUILD_NUMBER:-$extension_version}" "$plist"
done
[[ -n ${STUB_NO_PAGE:-} ]] || cp "$page" "$licenses/THIRD_PARTY_LICENSES.html"
[[ -n ${STUB_NO_SOURCE:-} ]] || printf "%s\n" "$source" >"$licenses/SOURCE.txt"
[[ -z ${STUB_BUILD_XATTR:-} ]] || xattr -w "$STUB_BUILD_XATTR" fixture "$app/Contents/Resources/Garim.icns"'
# The gh stand-in answers fetch-licence-page.sh: run 12, its macOS job
# succeeded, and its artifact is $GH_PAGE.
stub gh 'case "$1 $2" in
"run list") echo 12 ;;
"run view") echo success ;;
"run download")
    while [[ $# -gt 0 ]]; do [[ $1 != --dir ]] || dir=$2; shift; done
    cp "$GH_PAGE" "$dir/THIRD_PARTY_LICENSES.html" ;;
*) exit 1 ;;
esac'
stub hdiutil 'case $1 in
create)
    while [[ $# -gt 1 ]]; do [[ $1 != -srcfolder ]] || folder=$2; shift; done
    tar -cf "$1" -C "$folder" . ;;
verify) ;;
attach)
    while [[ $# -gt 1 ]]; do [[ $1 != -mountpoint ]] || mount=$2; shift; done
    echo "$mount" >"$STUB_STATE/attached"
    # A signal to release.sh (the parent) while the attach is under way: this
    # stand-in records its pid and goes on for longer than the case waits.
    if [[ -n ${STUB_SIGNAL_AT_ATTACH:-} ]]; then
        echo $$ >"$STUB_STATE/attach.pid"
        [[ -z ${STUB_IGNORE_TERM:-} ]] || trap "" TERM
        kill "-$STUB_SIGNAL_AT_ATTACH" $PPID
        /bin/sleep 20
    fi
    tar -xf "$1" -C "$mount" ;;
detach)
    mount=${!#}
    find "$mount" -mindepth 1 -delete
    rm -f "$STUB_STATE/attached"
    # Another process creating the output while the run is still going.
    [[ -z ${STUB_APPEAR:-} ]] || echo appeared >"$STUB_OUT/$STUB_APPEAR" ;;
*) exit 1 ;;
esac'
recording_script() {
    printf '#!/bin/bash\n# release-test.sh'"'"'s recording stand-in for %s.\n%s\n%s\n' "$1" "$record" "$2" >"$3"
    chmod +x "$3"
}

# The stand-ins for sign.sh and check-bundle.sh record the XML form of the
# GarimDeveloperTeam entry of the bundle they are given ($bundle), its lines
# joined by |, as "entry <stand-in> <call number>: <form or none>".
entry_record='label=${0##*/}
n=$(($(grep -c "^entry $label " "$STUB_SIDE") + 1))
form=$(plutil -extract GarimDeveloperTeam xml1 -o - "$bundle/Contents/Info.plist" 2>/dev/null | tr "\n" "|")
echo "entry $label $n: ${form:-none}" >>"$STUB_SIDE"'

# extension_tree <repository>: the inputs extension-inputs.sh reads (a
# fixture CMakeLists.txt, two Swift files and the rest), except release.sh
# and the fluent file, which make_repo writes, and usage-string.sh where the
# real one was copied in.
extension_tree() {
    local m=$1/platform/macos
    mkdir -p "$m/CameraExtension"
    printf '%s\n' 'include(Config/Version.cmake)' '# extension-inputs: begin' \
        'add_library(TestPicture STATIC' '  CameraExtension/Library.swift)' \
        'add_executable(CameraExtension' '  CameraExtension/main.swift)' '# extension-inputs: end' \
        'add_dependencies(Garim CameraExtension)' >"$m/CMakeLists.txt"
    echo 'let library = 1' >"$m/CameraExtension/Library.swift"
    echo 'let provider = 1' >"$m/CameraExtension/main.swift"
    echo '<plist/>' >"$m/CameraExtension/Info.plist.in"
    echo '<plist/>' >"$m/CameraExtension/CameraExtension.entitlements"
    printf '%s\n' '#!/usr/bin/env bash' 'extension_text=$(usage-string.sh --message extension-usage-description)' \
        '# extension-inputs: begin' 'plutil -replace X' '# extension-inputs: end' >"$m/scripts/bundle-host.sh"
    printf '%s\n' "cmake \\" '    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3' >"$m/scripts/build.sh"
    [[ -e $m/scripts/usage-string.sh ]] || echo '# fixture' >"$m/scripts/usage-string.sh"
    mkdir -p "$1/assets/not-running"
    # shellcheck disable=SC2059 # the picture's bytes are printf's format
    printf "$picture_bytes" >"$1/assets/not-running/not-running.png"
}

# make_repo <dir> <version> <tag: at | annotated | before | other | none> <check: stub | real>
#           [stale: a Swift file changed after the VERSION file was written, or empty]
#           [the VERSION file's profile-expires, default 2099-12-31]
make_repo() {
    local repo=$1 macos=$1/platform/macos/scripts
    mkdir -p "$macos" "$repo/models" "$repo/scripts"
    printf '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "%s"\n' "$2" >"$repo/Cargo.toml"
    printf '%s\n' "$manifest_text" >"$repo/models/MANIFEST.toml"
    printf '/target/\n/platform/macos/build/\n' >"$repo/.gitignore"
    # The extension's usage text, as the fixture bundle carries it, and the
    # two languages of its en.lproj and ko.lproj (the check's --i18n
    # requires exactly the directories that hold a macos.ftl).
    mkdir -p "$repo/i18n/en" "$repo/i18n/ko"
    echo 'extension-usage-description = Fixture extension text.' >"$repo/i18n/en/macos-extension.ftl"
    echo 'camera-usage-description = Fixture camera text.' >"$repo/i18n/en/macos.ftl"
    echo 'camera-usage-description = Fixture camera text, Korean.' >"$repo/i18n/ko/macos.ftl"
    echo '# fixture' >"$repo/scripts/fetch_onnxruntime.py"
    cp "$scripts/release.sh" "$scripts/notarize.sh" "$scripts/make-dmg.sh" "$scripts/lib-identity.sh" \
        "$scripts/lib-update-entry.sh" "$scripts/workspace-version.sh" "$scripts/fetch-licence-page.sh" \
        "$scripts/extension-version.sh" "$scripts/extension-inputs.sh" "$macos/"
    # sign.sh records the bundle's GarimDeveloperTeam entry; it can replace
    # the entry with another team, give a file of the app an attribute, or
    # put a symbolic link into it.
    # The leading --host, --keychain <file> and --extension-profile-not-before
    # <date> are recorded and then passed over.
    recording_script sign.sh 'while [[ $1 == --host || $1 == --keychain || $1 == --extension-profile-not-before ]]; do
    if [[ $1 == --host ]]; then shift; else shift 2; fi
done
printf "profiles: %s %s, regular files: %s\n" "$([[ -L $2 ]] && echo link)" \
        "$([[ -L $3 ]] && echo link)" "$(find "$(dirname "$2")" -type f | wc -l | tr -d " ")" >>"$STUB_SIDE"
bundle=$1
'"$entry_record"'
[[ -z $STUB_REWRITE_TEAM ]] || plutil -replace GarimDeveloperTeam -string "$STUB_REWRITE_TEAM" "$1/Contents/Info.plist"
[[ -z $STUB_XATTR ]] || xattr -w "$STUB_XATTR" "0081;00000000;Safari;" "$1/Contents/Resources/Garim.icns"
[[ -z $STUB_LINK ]] || ln -s Info.plist "$1/Contents/fixture-link"' \
        "$macos/sign.sh"
    if [[ $4 == real ]]; then
        cp "$scripts/check-bundle.sh" "$scripts/usage-string.sh" "$scripts/languages.sh" "$macos/"
    else
        # Fails, or terminates release.sh (its parent), on a bundle path
        # holding the given text.
        recording_script check-bundle.sh "$url_line
bundle=\$1
$entry_record
echo \"page: \$(grep -o 'the tag run page' \"\$1/Contents/Resources/licenses/THIRD_PARTY_LICENSES.html\" 2>/dev/null)\" >>\"\$STUB_SIDE\"
[[ -z \${STUB_SIGNAL_ON:-} || \$1 != *\"\$STUB_SIGNAL_ON\"* ]] || kill \"-\$STUB_SIGNAL\" \$PPID
[[ -z \${STUB_CHECK_FAILS_ON:-} || \$1 != *\"\$STUB_CHECK_FAILS_ON\"* ]]" "$macos/check-bundle.sh"
    fi
    extension_tree "$repo"
    # The recorded date lies far beyond the fixtures' profiles (which end
    # 2099-01-01) and never meets them: sign.sh is a stand-in here, and
    # check-bundle-contents-test.sh passes sign.sh its own date.
    printf 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\n' "$("$macos/extension-inputs.sh" "$repo")" \
        "${6:-2099-12-31}" >"$repo/platform/macos/CameraExtension/VERSION"
    [[ ${5:-} != stale ]] || echo 'let more = 2' >>"$repo/platform/macos/CameraExtension/main.swift"
    git -C "$repo" init -q
    git -C "$repo" add -A
    commit "$repo"
    case $3 in
    at) git -C "$repo" tag "v$2" ;;
    annotated) git -C "$repo" -c tag.gpgsign=false tag -a -m fixture "v$2" ;;
    before) git -C "$repo" tag "v$2" && echo more >"$repo/more" && git -C "$repo" add more && commit "$repo" ;;
    other) git -C "$repo" tag v9.9.9 ;;
    esac
}
commit() {
    git -C "$1" -c user.name=fixture -c user.email=fixture@example.invalid -c commit.gpgsign=false \
        commit -q -m fixture
}
make_repo "$tmp/repo" 0.1.0 at stub
make_repo "$tmp/repo-before" 0.1.0 before stub
make_repo "$tmp/repo-other" 0.1.0 other stub
make_repo "$tmp/repo-zero" 0.0.0 none stub
make_repo "$tmp/repo-real" 0.1.0 before real
make_repo "$tmp/repo-real-at" 0.1.0 at real
make_repo "$tmp/repo-real-next" 0.2.0 at real
make_repo "$tmp/repo-annotated" 0.1.0 annotated stub
make_repo "$tmp/repo-stale-at" 0.1.0 at stub stale
make_repo "$tmp/repo-stale-before" 0.1.0 before stub stale
# Five years after a 29 February: the day before 1 March is refused.
make_repo "$tmp/repo-leap-28" 0.1.0 at stub "" 2033-02-28
make_repo "$tmp/repo-leap-01" 0.1.0 at stub "" 2033-03-01
# A git that fails `status` and is the real one otherwise.
real_git=$(command -v git)
mkdir "$tmp/failing-git"
printf '#!/bin/bash\nfor a; do [[ $a != status ]] || { echo "git: fixture failure" >&2; exit 128; }; done\nexec "%s" "$@"\n' \
    "$real_git" >"$tmp/failing-git/git"
chmod +x "$tmp/failing-git/git"
# A shasum that fails on what release.sh hashes itself (a file on its
# standard input). extension-inputs.sh, which pipes its stream into it and
# hashes the not-running picture by its path at step 1, is handed to the
# real one, so that the run reaches the step it names.
mkdir "$tmp/failing-shasum"
printf '#!/bin/bash\n[[ ! -p /dev/stdin && ${!#} != */assets/not-running/not-running.png ]] || exec "%s" "$@"\necho "shasum: fixture failure" >&2\nexit 1\n' \
    "$(command -v shasum)" >"$tmp/failing-shasum/shasum"
chmod +x "$tmp/failing-shasum/shasum"
# A mkdir that records its arguments, one call a line, in $STUB_STATE/mkdir-log.
mkdir "$tmp/recording-mkdir"
printf '#!/bin/bash\nprintf "%%s\\n" "$*" >>"$STUB_STATE/mkdir-log"\nexec /bin/mkdir "$@"\n' \
    >"$tmp/recording-mkdir/mkdir"
chmod +x "$tmp/recording-mkdir/mkdir"
# An archive of the fixture app, for runs of the signing form before the
# for-signing case has made one.
/usr/bin/ditto -c -k --keepParent "$fixture_app" "$tmp/fixture-bundle.zip"

# run_release <case> <repo> [arguments...]: release.sh with the stand-ins and
# --out $tmp/out/<case> (made here; an --out in the arguments comes later
# and wins); $status, $output, $transcript (normalised), $side. The
# environment of a case comes from the STUB_* variables named below, from
# $extra_env (assignments such as RUSTFLAGS=...) and from $extra_path (a
# directory put first on PATH).
extra_env=()
extra_path=""
# The runner's own Cargo and Rust variables are not passed on: the signed
# form refuses most of them, and CARGO_HOME would name a file outside the
# fixture.
inherited=()
for variable in $(compgen -e); do
    case $variable in
    CARGO_* | __CARGO_* | RUSTC* | RUSTFLAGS | RUSTDOCFLAGS | RUSTUP_TOOLCHAIN | MACOSX_DEPLOYMENT_TARGET)
        inherited+=(-u "$variable")
        ;;
    esac
done
run_release() {
    local name=$1 repo=$2 log=$tmp/logs/$1 head
    shift 2
    out_dir=$tmp/out/$name
    mkdir -p "$out_dir"
    : >"$log"
    : >"$log.side"
    head=$(git -C "$repo" rev-parse HEAD)
    status=0
    output=$(env ${inherited[@]+"${inherited[@]}"} PATH="${extra_path:+$extra_path:}$tmp/stubs:$PATH" \
        HOME="$tmp/home" TMPDIR="$tmp/rtmp" STUB_LOG="$log" STUB_SIDE="$log.side" \
        STUB_OUT="$out_dir" STUB_STATE="$tmp/state" STUB_RUNTIME="$tmp/runtime/osx-arm64" FIXTURE_APP="$fixture_app" \
        STUB_IDENTITY="$fixture_identity" STUB_TEAM="$fixture_team" STUB_IDENTITIES="${STUB_IDENTITIES:-1}" \
        STUB_NO_PAGE="${STUB_NO_PAGE:-}" STUB_NO_SOURCE="${STUB_NO_SOURCE:-}" \
        STUB_CHECK_FAILS_ON="${STUB_CHECK_FAILS_ON:-}" STUB_SIGNAL_ON="${STUB_SIGNAL_ON:-}" \
        STUB_SIGNAL="${STUB_SIGNAL:-TERM}" STUB_SIGNAL_AT_ATTACH="${STUB_SIGNAL_AT_ATTACH:-}" \
        STUB_IGNORE_TERM="${STUB_IGNORE_TERM:-}" \
        STUB_NOTARY_STATUS="${STUB_NOTARY_STATUS:-}" STUB_FAILS="${STUB_FAILS:-}" \
        STUB_BUILD_NUMBER="${STUB_BUILD_NUMBER:-}" STUB_EXTENSION_AS_HOST="${STUB_EXTENSION_AS_HOST:-}" STUB_APPEAR="${STUB_APPEAR:-}" GH_PAGE="$gh_page" \
        STUB_REWRITE_TEAM="${STUB_REWRITE_TEAM:-}" STUB_XATTR="${STUB_XATTR:-}" STUB_MV_AT="${STUB_MV_AT:-}" \
        STUB_BUILD_XATTR="${STUB_BUILD_XATTR:-}" STUB_LINK="${STUB_LINK:-}" \
        STUB_REQUIREMENT_FAILS_ON="${STUB_REQUIREMENT_FAILS_ON:-}" STUB_MV_ACTION="${STUB_MV_ACTION:-}" \
        STUB_TODAY="${STUB_TODAY:-2026-01-01}" \
        ${extra_env[@]+"${extra_env[@]}"} ${runner[@]+"${runner[@]}"} \
        "$repo/platform/macos/scripts/release.sh" --out "$out_dir" "$@" 2>&1) || status=$?
    transcript=$(sed -e "s#$tmp/rtmp/garim-release\.[A-Za-z0-9]*#<WORK>#g" \
        -e "s#$tmp/rtmp/garim-dmg\.[A-Za-z0-9]*#<STAGE>#g" \
        -e "s#$tmp/rtmp/garim-notarize\.[A-Za-z0-9]*#<NTMP>#g" \
        -e "s#$tmp/rtmp/garim-page\.[A-Za-z0-9]*#<PAGEDL>#g" \
        -e "s#$head#<SHA>#g" -e "s#$fixture_identity#<IDENTITY>#g" -e "s#$fixture_team#<TEAM>#g" \
        -e "s#$keychain#<KEYCHAIN>#g" -e "s#$tmp#<TMP>#g" "$log")
    side=$(cat "$log.side")
}
# The page the gh stand-in hands over as the tag's run's artifact.
gh_page=$tmp/gh-page.html
printf '<html><body><p>%s</p><p>the tag run page</p></body></html>\n' "$page_mark" >"$gh_page"
signed=(--app-profile "$tmp/home/profiles/app.provisionprofile"
    --extension-profile "$tmp/home/profiles/extension.provisionprofile" --notary-profile fixture-notary)
unsigned=(--unsigned --third-party-licences "$page")
# A keychain file outside the checkout for --keychain; no stand-in opens it.
keychain=$tmp/home/signing.keychain-db
printf 'fixture keychain\n' >"$keychain"
# left_clean: no work directory, no attached volume.
left_clean() { [[ -z $(ls -A "$tmp/rtmp") && ! -e $tmp/state/attached ]]; }
# lines <prefix>: the transcript's lines that start with <prefix>.
lines() { grep -E "^$1" <<<"$transcript" || true; }
# check_lines_say <want --release: 1|0> [count, default 2]: the check-bundle
# lines (two unsigned; three signed: the bundle before and after its
# developer team is written, and the mounted app), each with the manifests
# and the repository's i18n directory, and --release as wanted.
check_lines_say() {
    local line count=0
    while IFS= read -r line; do
        [[ -n $line ]] || continue
        count=$((count + 1))
        [[ $line == *" --workspace-manifest "* && $line == *" --manifest "* && $line == *" --i18n <TMP>/repo"*"/i18n"* ]] ||
            return 1
        if (($1)); then [[ $line == *" --release" ]] || return 1; else [[ $line != *--release* ]] || return 1; fi
    done <<<"$(lines check-bundle.sh)"
    ((count == ${2:-2}))
}
# source_line_is <text>: what cmake was given for SOURCE.txt.
source_line_is() {
    local want
    want=$(printf '%q' "-DGARIM_SOURCE=$1")
    [[ $(lines cmake) == *" $want" ]]
}
image_in_out() { [[ $(ls -A "$out_dir") == "$1" && -f $out_dir/$1 ]]; }
# release_in_out <image>: --out holds exactly the signed image, the update
# file of the same version, and a checksum file beside each.
release_in_out() {
    local zip=${1%.dmg}.zip f
    [[ $(ls -A "$out_dir") == "$1"$'\n'"$1.sha256"$'\n'"$zip"$'\n'"$zip.sha256" ]] || return 1
    for f in "$1" "$1.sha256" "$zip" "$zip.sha256"; do [[ -f $out_dir/$f ]] || return 1; done
}

# ---- the signed path -------------------------------------------------------------

run_release signed "$tmp/repo" "${signed[@]}"
ok=0
golden=$(tr -d '\r' <"$scripts/tests/release-signed-commands.golden")
[[ $status == 0 && $transcript == "$golden" ]] && ok=1
report the_signed_path_runs_the_designed_commands $ok \
    "status $status; diff: $(diff <(printf '%s\n' "$golden") <(printf '%s\n' "$transcript") || true)"
signed_transcript=$transcript signed_output=$output signed_side=$side

ok=0
[[ $status == 0 ]] && check_lines_say 1 3 && source_line_is "$url v0.1.0" &&
    [[ $output == "release.sh: signed release of v0.1.0 (HEAD is at its tag)"* &&
        $output == *"signed, notarised and stapled" ]] && ok=1
report the_signed_path_checks_with_release_and_names_the_tag $ok

# The page is the tag's run's artifact: gh is asked for the tag's commit and
# ref, and the bundle's page is what it handed over.
ok=0
[[ $(lines 'gh run list') == *" --commit <SHA> "*'headBranch\ ==\ \"v0.1.0\"'* &&
    $(lines cmake) == *" -DGARIM_THIRD_PARTY_LICENCES=<WORK>/page/THIRD_PARTY_LICENSES.html "* &&
    $signed_side == *"page: the tag run page"* ]] && ok=1
report the_signed_path_takes_the_page_of_the_tags_run $ok

ok=1
stapled=()
while IFS= read -r line; do
    target=""
    case $line in
    "xcrun stapler staple "*) stapled+=("${line#xcrun stapler staple }") ;;
    "sign.sh "*) target=$(awk '{ for (i = 1; i <= NF; i++) if ($i ~ /Garim\.app$/) { print $i; exit } }' <<<"$line") ;;
    "codesign "*" --sign "* | "codesign "*" -s "*) target=${line##* } ;;
    esac
    [[ -n $target ]] || continue
    for s in ${stapled[@]+"${stapled[@]}"}; do
        [[ $target == "$s" || $target == "$s/"* ]] && ok=0
        [[ $s == *Garim.app && ($target == *Garim.app || $target == *Garim.app/*) ]] && ok=0
    done
done <<<"$signed_transcript"
((${#stapled[@]} == 2)) || ok=0
report nothing_is_signed_after_it_is_stapled $ok "stapled: ${stapled[*]-}"

ok=0
grep -qxF 'codesign --sign <IDENTITY> --timestamp -i me.netwalk.garim.dmg <WORK>/Garim-0.1.0-macos-arm64.dmg' \
    <<<"$signed_transcript" && ok=1
report the_image_is_signed_with_an_identifier_and_a_timestamp $ok

# The codesign stand-in prints the identity's name and hash on --sign and
# --verify; what reaches the output is redacted.
ok=0
[[ $signed_output == *"Garim-0.1.0-macos-arm64.dmg: signed by <NAME> <IDENTITY>"* &&
    $signed_output == *"Garim.app: valid on disk, <NAME>"* ]] && ok=1
report the_image_signing_output_is_redacted $ok

ok=0
grep -qxF 'profiles: link link, regular files: 0' <<<"$signed_side" && ok=1
report no_profile_content_is_copied_into_the_work_directory $ok "$(grep profiles <<<"$signed_side" || true)"

ok=0
[[ -n $signed_side ]] && ! grep -q '^out=[1-9]' <<<"$signed_side" && release_in_out Garim-0.1.0-macos-arm64.dmg &&
    left_clean && ok=1
report the_image_reaches_out_only_after_every_check $ok

# With --keychain, each command that uses a key names the keychain and no
# other command changes: the golden file with the keychain added to the
# identity's look, sign.sh, both submissions and the image's signing.
run_release keychain "$tmp/repo" "${signed[@]}" --keychain "$keychain"
expected=$(tr -d '\r' <"$scripts/tests/release-signed-commands.golden" | sed \
    -e 's#^security find-identity -v -p codesigning$#& <KEYCHAIN>#' \
    -e 's#^sign\.sh --host #&--keychain <KEYCHAIN> #' \
    -e 's#^\(xcrun notarytool submit .* --keychain-profile fixture-notary\) #\1 --keychain <KEYCHAIN> #' \
    -e 's#^codesign --sign <IDENTITY> #&--keychain <KEYCHAIN> #')
ok=0
[[ $status == 0 && $(grep -c '<KEYCHAIN>' <<<"$expected") == 5 && $transcript == "$expected" ]] && ok=1
report a_keychain_reaches_every_command_that_uses_a_key $ok \
    "status $status; diff: $(diff <(printf '%s\n' "$expected") <(printf '%s\n' "$transcript") || true)"

# The checksum file is the text-mode line of `shasum -a 256`: the digest, two
# spaces, the image's name; one line with its newline (wc -l counts it).
release_image=Garim-0.1.0-macos-arm64.dmg
sum_file=$tmp/out/signed/$release_image.sha256
# printed_sha256 <file name>: the sha256 line printed two lines after the name.
printed_sha256() { grep -A2 -xF "$1" <<<"$signed_output" | sed -n '3s/^sha256 //p'; }
hex=$(printed_sha256 "$release_image")
ok=0
[[ $hex =~ ^[0-9a-f]{64}$ && $(<"$sum_file") == "$hex  $release_image" && $(wc -l <"$sum_file" | tr -d ' ') == 1 ]] &&
    (cd "$tmp/out/signed" && shasum -a 256 --strict -c "$release_image.sha256" >/dev/null) && ok=1
report the_signed_form_writes_the_images_checksum_beside_it $ok "$(cat "$sum_file" 2>&1)"
ok=0
[[ -f $sum_file && $(<"$sum_file") != */* && $(<"$sum_file") == *"  $release_image" ]] && ok=1
report the_checksum_names_the_file_without_a_directory $ok "$(cat "$sum_file" 2>&1)"

ok=1
for secret in "$fixture_identity" "$fixture_team" "Example Name" "$tmp/home" "PROFILE CONTENT"; do
    [[ $signed_output != *"$secret"* ]] || ok=0
done
[[ $signed_output == *"sha256 "* && $signed_output == *"Cargo configuration outside the checkout that cargo reads:"* ]] || ok=0
report no_identity_or_home_path_is_printed $ok

ok=0
[[ $signed_output == *$'\n'"release.sh: Rust toolchain: stable-aarch64-apple-darwin (overridden by ~/elsewhere)"$'\n'* ]] &&
    ok=1
report the_active_toolchain_is_printed_with_home_as_a_tilde $ok

# A rustup that prints its first line and then about 1 MB, more than a
# pipe holds: it models a program that ignores SIGPIPE and fails when a
# write fails (rustup, a Rust program, gets EPIPE whatever the shell's
# signals), so a reader that stops after the first line makes it exit 1.
# Its own directory: the shared stand-in serves the other cases.
mkdir "$tmp/long-rustup"
printf '%s\n' '#!/bin/bash' 'trap "" PIPE' '[[ $* == "show active-toolchain" ]] || exit 1' \
    'echo "stable-aarch64-apple-darwin (overridden by $HOME/elsewhere)" || exit 1' \
    'filler=$(printf "%01000d" 0)' \
    'for ((i = 0; i < 1000; i++)); do echo "$filler" || exit 1; done 2>/dev/null' \
    >"$tmp/long-rustup/rustup"
chmod +x "$tmp/long-rustup/rustup"
extra_path=$tmp/long-rustup
run_release long-rustup "$tmp/repo" "${signed[@]}"
extra_path=""
# The first line, and none of the stand-in's later lines.
ok=0
filler=$(printf '%01000d' 0)
[[ $output == *$'\n'"release.sh: Rust toolchain: stable-aarch64-apple-darwin (overridden by ~/elsewhere)"$'\n'* &&
    $(grep -cxF -- "$filler" <<<"$output" || true) == 0 ]] && ok=1
report the_toolchain_line_is_rustups_first_line $ok "$(grep 'Rust toolchain' <<<"$output" || true)"

# The entry's XML form as plutil prints it, joined as the stand-ins record it.
entry_form="<?xml version=\"1.0\" encoding=\"UTF-8\"?>|<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">|<plist version=\"1.0\">|<string>$fixture_team</string>|</plist>|"
ok=0
grep -qxF "entry check-bundle.sh 1: none" <<<"$signed_side" &&
    grep -qxF "entry check-bundle.sh 2: $entry_form" <<<"$signed_side" &&
    grep -qxF "entry sign.sh 1: $entry_form" <<<"$signed_side" && ok=1
report the_signed_bundle_names_the_developer_team_before_it_is_checked_and_signed $ok \
    "$(grep '^entry ' <<<"$signed_side" | sed "s#$fixture_team#<TEAM>#g" || true)"

# The update file and its checksum file beside the image's pair.
release_zip=Garim-0.1.0-macos-arm64.zip
zip_file=$tmp/out/signed/$release_zip
zip_hex=$(printed_sha256 "$release_zip")
zip_listing=$(zipinfo -1 "$zip_file" 2>&1 || true)
ok=0
[[ $(ls -A "$tmp/out/signed") == "$release_image"$'\n'"$release_image.sha256"$'\n'"$release_zip"$'\n'"$release_zip.sha256" &&
    $zip_hex =~ ^[0-9a-f]{64}$ && $(shasum -a 256 <"$zip_file" | cut -c1-64) == "$zip_hex" &&
    $(<"$zip_file.sha256") == "$zip_hex  $release_zip" && $(wc -l <"$zip_file.sha256" | tr -d ' ') == 1 ]] &&
    (cd "$tmp/out/signed" && shasum -a 256 --strict -c "$release_zip.sha256" >/dev/null) &&
    ! grep -qv '^Garim\.app/' <<<"$zip_listing" && ! grep -q '__MACOSX/' <<<"$zip_listing" && ok=1
report the_signed_path_leaves_the_update_file_and_its_checksum $ok "$(ls -A "$tmp/out/signed")"

# The bundle archive the one-run form packs and unpacks stays in its work
# directory.
ok=0
out_dir=$tmp/out/signed
release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report the_one_run_form_leaves_no_archive $ok "$(ls -A "$tmp/out/signed")"

ok=0
nine='^Garim-0\.1\.0-macos-arm64\.dmg
size [0-9]+ bytes
sha256 [0-9a-f]{64}
Garim-0\.1\.0-macos-arm64\.zip
size [0-9]+ bytes
sha256 [0-9a-f]{64}
Garim-0\.1\.0-macos-arm64\.dmg\.sha256
Garim-0\.1\.0-macos-arm64\.zip\.sha256
signed, notarised and stapled$'
[[ $(tail -n 9 <<<"$signed_output") =~ $nine ]] && ok=1
report the_signed_output_is_the_image_block_then_the_update_file_block $ok

ok=0
[[ $signed_output == *$'\n'"the update file's app names the signing team and satisfies the update requirement"$'\n'* &&
    $signed_output == *$'\n'"the image's app names the signing team and satisfies the update requirement"$'\n'* ]] && ok=1
report both_apps_are_checked_against_the_update_requirement $ok

# The xcrun stand-in marks an app it staples: the zip was made after that.
ok=0
grep -qxF Garim.app/Contents/fixture-stapled <<<"$zip_listing" && ok=1
report the_update_file_holds_the_stapled_app $ok

ok=0
[[ $(grep -c '^check-bundle\.sh .* --developer-team required --release$' <<<"$signed_transcript") == 2 ]] && ok=1
report the_bundle_check_demands_the_developer_team_at_both_steps_when_signed $ok
run_release annotated "$tmp/repo-annotated" "${signed[@]}"
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report an_annotated_tag_at_head_is_the_tag $ok "status $status"

STUB_CHECK_FAILS_ON=/mnt/ run_release failing-mounted "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 1 && $(lines 'hdiutil (attach|detach)') == *"attach "*$'\n'"hdiutil detach <WORK>/mnt" &&
    -z $(ls -A "$out_dir") ]] && left_clean && ok=1
report a_failure_while_mounted_detaches_the_volume $ok "status $status"

# signalled <signal> <exit status>: the last run ended by that signal, the
# volume detached, nothing in --out and nothing left behind.
signalled() {
    [[ $status == "$2" && $(lines 'hdiutil (attach|detach)') == *"attach "*$'\n'"hdiutil detach <WORK>/mnt" &&
        -z $(ls -A "$out_dir") ]] && left_clean
}
ok=0
STUB_SIGNAL_ON=/mnt/ STUB_SIGNAL=TERM run_release terminated "$tmp/repo" "${signed[@]}"
signalled TERM 143 && ok=1
report a_terminated_run_detaches_and_removes_its_work_directory $ok "status $status"
ok=0
STUB_SIGNAL_ON=/mnt/ STUB_SIGNAL=HUP run_release hung-up "$tmp/repo" "${signed[@]}"
signalled HUP 129 && ok=1
report a_hangup_detaches_and_removes_its_work_directory $ok "status $status"

# The signal arrives while hdiutil attach still runs: the volume is detached
# all the same, and the running attach is ended before the work directory is
# removed (its stand-in would go on for 20 s).
rm -f "$tmp/state/attach.pid"
started=$SECONDS
STUB_SIGNAL_AT_ATTACH=TERM run_release signal-at-attach "$tmp/repo" "${signed[@]}"
ok=0
attach_pid=$(cat "$tmp/state/attach.pid" 2>/dev/null || echo none)
signalled TERM 143 && ((SECONDS - started < 15)) && [[ $attach_pid != none ]] &&
    ! kill -0 "$attach_pid" 2>/dev/null && ok=1
report a_signal_during_the_attach_detaches_and_ends_the_attach $ok "status $status, pid $attach_pid"

# A command that ignores TERM: after its 5 s wait cleanup says so, and goes on.
rm -f "$tmp/state/attach.pid"
STUB_SIGNAL_AT_ATTACH=TERM STUB_IGNORE_TERM=1 run_release term-ignored "$tmp/repo" "${signed[@]}"
attach_pid=$(cat "$tmp/state/attach.pid" 2>/dev/null || echo none)
[[ $attach_pid == none ]] || kill -KILL "$attach_pid" 2>/dev/null || true
ok=0
[[ $status == 143 && $(grep -c '^release.sh: a command did not end on TERM$' <<<"$output") == 1 ]] && ok=1
rm -f "$tmp/state/attached"
report a_command_that_ignores_term_is_named_after_the_wait $ok "status $status: $output"

STUB_NOTARY_STATUS=Invalid run_release rejected "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 1 && $output == *"notarisation was not accepted"* && -z $(lines 'xcrun stapler') &&
    -z $(ls -A "$out_dir") ]] && left_clean && ok=1
report a_rejected_notarisation_leaves_no_image_and_no_work_directory $ok "status $status"

# Named once: for a command of the step itself (cmake), and for a pipeline
# inside $(...) (the SHA-256 of step 12), whose subshell runs the ERR trap
# too. (A single external command inside $(...) is exec'd without one.)
ok=1
STUB_FAILS=cmake run_release failing-cmake "$tmp/repo" "${signed[@]}"
[[ $status == 1 && $(grep -c '^release.sh: step 3 (configure) failed$' <<<"$output") == 1 ]] && left_clean || ok=0
extra_path=$tmp/failing-shasum
run_release failing-shasum "$tmp/repo" "${unsigned[@]}"
extra_path=""
[[ $status == 1 && $(grep -c '^release.sh: step 12 (move the image to --out) failed$' <<<"$output") == 1 ]] &&
    left_clean || ok=0
extra_path=$tmp/failing-shasum
run_release failing-shasum-signed "$tmp/repo" "${signed[@]}"
[[ $status == 1 && $(grep -c '^release.sh: step 5b (pack the bundle) failed$' <<<"$output") == 1 ]] &&
    left_clean || ok=0
run_release failing-shasum-sign-bundle "$tmp/repo" --sign-bundle "$tmp/fixture-bundle.zip" \
    --bundle-sha256 "$(shasum -a 256 <"$tmp/fixture-bundle.zip" | cut -c1-64)" "${signed[@]}"
[[ $status == 1 && $(grep -c '^release.sh: step 5c (check the bundle archive) failed$' <<<"$output") == 1 ]] &&
    left_clean || ok=0
extra_path=""
report a_failed_step_is_named_on_stderr $ok "status $status: $output"

STUB_APPEAR=Garim-0.1.0-macos-arm64.dmg run_release appearing "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 1 && $(cat "$out_dir/Garim-0.1.0-macos-arm64.dmg") == appeared &&
    $output == *"appeared in --out during the run"* ]] && left_clean && ok=1
report an_image_that_appears_in_out_during_the_run_is_not_overwritten $ok "status $status"

STUB_APPEAR=Garim-0.1.0-macos-arm64.dmg.sha256 run_release appearing-sum "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.dmg.sha256 &&
    $(cat "$out_dir/Garim-0.1.0-macos-arm64.dmg.sha256") == appeared &&
    $output == *"Garim-0.1.0-macos-arm64.dmg.sha256 appeared in --out during the run; it was not overwritten"* ]] &&
    left_clean && ok=1
report a_checksum_file_that_appears_during_the_run_is_not_overwritten_and_nothing_is_moved $ok "status $status"

# An mv that, on call $STUB_MV_AT of its calls into --out (1 the image,
# 2 its checksum, 3 the update file, 4 its checksum; make-dmg.sh's goes
# elsewhere), lets a file appear at the target before it moves.
mkdir "$tmp/appearing-mv"
printf '%s\n' '#!/bin/bash' \
    '[[ ${!#%/} == "$STUB_OUT" ]] || exec /bin/mv "$@"' \
    'n=$(($(cat "$STUB_STATE/mv-count" 2>/dev/null || echo 0) + 1))' \
    'echo "$n" >"$STUB_STATE/mv-count"' \
    'from=$(($# - 1))' \
    '((n != STUB_MV_AT)) || echo appeared >"$STUB_OUT/$(basename "${!from}")"' \
    'exec /bin/mv "$@"' >"$tmp/appearing-mv/mv"
chmod +x "$tmp/appearing-mv/mv"
rm -f "$tmp/state/mv-count"
extra_path=$tmp/appearing-mv
STUB_MV_AT=2 run_release appearing-between "$tmp/repo" "${signed[@]}"
extra_path=""
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.dmg.sha256 &&
    $(cat "$out_dir/Garim-0.1.0-macos-arm64.dmg.sha256") == appeared &&
    $output == *"release.sh: Garim-0.1.0-macos-arm64.dmg's checksum could not be put beside it in --out: Garim-0.1.0-macos-arm64.dmg.sha256 appeared in --out during the run and was not overwritten"* &&
    $output == *"release.sh: removed Garim-0.1.0-macos-arm64.dmg from --out: the run did not finish"* ]] &&
    left_clean && ok=1
report a_checksum_file_that_appears_between_the_two_moves_leaves_nothing_of_the_run_and_says_so $ok "status $status: $output"

# A shasum whose check fails: the checksum just moved is taken back out.
mkdir "$tmp/nonverifying-shasum"
printf '%s\n' '#!/bin/bash' 'for a; do [[ $a != -c ]] || { echo "shasum -c" >>"$STUB_SIDE"; exit 1; }; done' \
    'exec /usr/bin/shasum "$@"' \
    >"$tmp/nonverifying-shasum/shasum"
chmod +x "$tmp/nonverifying-shasum/shasum"
extra_path=$tmp/nonverifying-shasum
run_release nonverifying "$tmp/repo" "${signed[@]}"
extra_path=""
ok=0
[[ $status == 1 && -z $(ls -A "$out_dir") &&
    $output == *"release.sh: Garim-0.1.0-macos-arm64.dmg in --out does not match the image that was built; it is not to be uploaded"$'\n'* &&
    $output == *"release.sh: removed Garim-0.1.0-macos-arm64.dmg from --out: the run did not finish"* ]] &&
    left_clean && ok=1
report a_checksum_that_does_not_verify_is_removed_and_nothing_of_the_run_stays $ok "status $status: $output"

# The same failure with release.sh's stderr closed: every message of the
# clean-up fails to write, and the clean-up still takes back the image and
# removes the work directory.
extra_path=$tmp/nonverifying-shasum
# shellcheck disable=SC2016 # expanded by the inner bash
runner=(/bin/bash -c 'exec "$0" "$@" 2>&-')
run_release closed-stderr "$tmp/repo" "${signed[@]}"
runner=()
extra_path=""
ok=0
# The stand-in's -c call runs only after the image's move: the hand-over was reached.
[[ $status == 1 && -z $(ls -A "$out_dir") && $side == *"shasum -c"* ]] && left_clean && ok=1
report a_closed_stderr_does_not_stop_the_clean_up $ok "status $status: $output"

# An mv that, after its move into --out number $STUB_MV_AT (default 1, the
# image's), changes one byte of the file there, keeping its size (the size
# check after the move would catch a longer file first); real shasum. The
# check must read the image in --out, not the one in the work directory.
mkdir "$tmp/changing-mv"
printf '%s\n' '#!/bin/bash' \
    '[[ ${!#%/} == "$STUB_OUT" ]] || exec /bin/mv "$@"' \
    'n=$(($(cat "$STUB_STATE/mv-count" 2>/dev/null || echo 0) + 1))' \
    'echo "$n" >"$STUB_STATE/mv-count"' \
    'from=$(($# - 1))' \
    '/bin/mv "$@" || exit' \
    '((n != ${STUB_MV_AT:-1})) || printf x | dd of="$STUB_OUT/$(basename "${!from}")" bs=1 seek=0 conv=notrunc 2>/dev/null' \
    >"$tmp/changing-mv/mv"
chmod +x "$tmp/changing-mv/mv"
rm -f "$tmp/state/mv-count"
extra_path=$tmp/changing-mv
run_release changed-after-move "$tmp/repo" "${signed[@]}"
extra_path=""
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.dmg &&
    $output == *"Garim-0.1.0-macos-arm64.dmg in --out does not match the image that was built; it is not to be uploaded"* ]] &&
    left_clean && ok=1
report an_image_changed_in_out_after_the_move_does_not_verify_and_its_checksum_is_removed $ok "status $status: $output"

# failed_empty: the last run failed, left nothing in --out and nothing behind.
failed_empty() { [[ $status == 1 && -z $(ls -A "$out_dir") ]] && left_clean; }

# sign.sh's stand-in puts another well-formed team into the signed bundle.
STUB_REWRITE_TEAM=ZYXWV98765 run_release other-team "$tmp/repo" "${signed[@]}"
ok=0
failed_empty && [[ $output == *$'\n'"update entry: GarimDeveloperTeam in "*"/unpacked/Garim.app/Contents/Info.plist is not the team of the signing identity"$'\n'* &&
    $output == *$'\n'"release.sh: the update file's app is not one an installed Garim would accept"* &&
    $output != *ZYXWV98765* && $output != *"$fixture_team"* ]] && ok=1
report an_entry_that_is_not_the_signing_team_fails_the_release $ok "status $status"

STUB_REQUIREMENT_FAILS_ON=unpacked run_release requirement-unpacked "$tmp/repo" "${signed[@]}"
ok=0
failed_empty && [[ $output == *$'\n'"update entry: the update file's app does not satisfy the update requirement"$'\n'* &&
    $output == *$'\n'"release.sh: the update file's app is not one an installed Garim would accept"* ]] && ok=1
report a_requirement_the_update_files_app_fails_fails_the_release $ok "status $status"
STUB_REQUIREMENT_FAILS_ON=mnt run_release requirement-mnt "$tmp/repo" "${signed[@]}"
ok=0
failed_empty && [[ $output == *$'\n'"update entry: the image's app does not satisfy the update requirement"$'\n'* &&
    $output == *$'\n'"release.sh: the image's app is not one an installed Garim would accept"* ]] && ok=1
report a_requirement_the_images_app_fails_fails_the_release $ok "status $status"

# These reach only the check on the app before it is zipped; the checks on
# the unpacked tree cannot be reached with the real ditto.
# The real sign.sh's own check refuses a quarantined input earlier; this
# refusal guards against the attribute arriving later (notarising, stapling).
STUB_XATTR=com.apple.quarantine run_release quarantined "$tmp/repo" "${signed[@]}"
ok=0
failed_empty && [[ $output == *$'\n'"update entry: "*"/signing/Garim.app carries com.apple.quarantine"$'\n'* &&
    $output == *$'\n'"release.sh: the app carries a quarantine attribute; the update file is not made from it"* ]] && ok=1
report a_quarantined_app_makes_no_update_file $ok "status $status"
STUB_XATTR=com.example.x run_release other-attribute "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report another_attribute_does_not_stop_the_update_file $ok "status $status: $output"

# A link in the signed app: the update file holding it is refused before it
# is unpacked (the recording mkdir never made <WORK>/unpacked).
rm -f "$tmp/state/mkdir-log"
extra_path=$tmp/recording-mkdir
STUB_LINK=1 run_release update-file-link "$tmp/repo" "${signed[@]}"
extra_path=""
ok=0
failed_empty && [[ $output == *$'\n'"release.sh: the update file holds an entry that is not a plain file or directory"* && -s $tmp/state/mkdir-log ]] &&
    ! grep -q '/unpacked$' "$tmp/state/mkdir-log" && ok=1
report an_update_file_holding_a_link_is_refused_before_it_is_unpacked $ok "status $status: $output"

# Another file appears under each of the four names in turn just before
# its move: it is left as it is, named, and nothing of the run stays.
n=0
for f in Garim-0.1.0-macos-arm64.dmg Garim-0.1.0-macos-arm64.dmg.sha256 Garim-0.1.0-macos-arm64.zip \
    Garim-0.1.0-macos-arm64.zip.sha256; do
    n=$((n + 1))
    rm -f "$tmp/state/mv-count"
    extra_path=$tmp/appearing-mv
    STUB_MV_AT=$n run_release "appearing-at-$n" "$tmp/repo" "${signed[@]}"
    extra_path=""
    ok=0
    [[ $status == 1 && $(ls -A "$out_dir") == "$f" && $(cat "$out_dir/$f") == appeared &&
        $output == *"$f appeared in --out during the run"* ]] && left_clean && ok=1
    report "a_file_appearing_in_out_is_not_overwritten_and_nothing_of_the_run_stays ($f)" $ok "status $status: $output"
done

# An mv that, at its move into --out number $STUB_MV_AT, does
# $STUB_MV_ACTION: term-before (TERM to release.sh, its parent, and no
# move), term-after (the move, then TERM) or lock (the move, then the file
# made unreadable).
mkdir "$tmp/acting-mv"
printf '%s\n' '#!/bin/bash' \
    '[[ ${!#%/} == "$STUB_OUT" ]] || exec /bin/mv "$@"' \
    'n=$(($(cat "$STUB_STATE/mv-count" 2>/dev/null || echo 0) + 1))' \
    'echo "$n" >"$STUB_STATE/mv-count"' \
    'from=$(($# - 1))' \
    'target=$STUB_OUT/$(basename "${!from}")' \
    '((n != STUB_MV_AT)) || [[ $STUB_MV_ACTION != term-before ]] || { kill -TERM $PPID; exit 0; }' \
    '/bin/mv "$@" || exit' \
    '((n != STUB_MV_AT)) || [[ $STUB_MV_ACTION != term-after ]] || kill -TERM $PPID' \
    '((n != STUB_MV_AT)) || [[ $STUB_MV_ACTION != lock ]] || chmod 000 "$target"' \
    >"$tmp/acting-mv/mv"
chmod +x "$tmp/acting-mv/mv"
# acting_run <case> <move number> <action>
acting_run() {
    rm -f "$tmp/state/mv-count"
    extra_path=$tmp/acting-mv
    STUB_MV_AT=$2 STUB_MV_ACTION=$3 run_release "$1" "$tmp/repo" "${signed[@]}"
    extra_path=""
}
removed_line() { echo "release.sh: removed $1 from --out: the run did not finish"; }

acting_run term-in-hand-over 4 term-after
ok=0
[[ $status == 143 && -z $(ls -A "$out_dir") ]] && left_clean && ok=1
for f in Garim-0.1.0-macos-arm64.dmg Garim-0.1.0-macos-arm64.dmg.sha256 Garim-0.1.0-macos-arm64.zip \
    Garim-0.1.0-macos-arm64.zip.sha256; do
    grep -qxF "$(removed_line "$f")" <<<"$output" || ok=0
done
report a_term_during_the_hand_over_leaves_nothing_of_the_run $ok "status $status: $output"

acting_run term-before-move 3 term-before
ok=0
[[ $status == 143 && -z $(ls -A "$out_dir") ]] && left_clean &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64.dmg.sha256)" <<<"$output" &&
    [[ $output != *"Garim-0.1.0-macos-arm64.zip "* ]] && ok=1
report a_term_between_listing_and_moving_leaves_nothing_of_the_run $ok "status $status: $output"

rm -f "$tmp/state/mv-count"
extra_path=$tmp/changing-mv
STUB_MV_AT=3 run_release changed-zip "$tmp/repo" "${signed[@]}"
extra_path=""
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.zip &&
    $output == *$'\n'"release.sh: Garim-0.1.0-macos-arm64.zip in --out does not match the update file that was built; it is not to be uploaded"$'\n'* &&
    $output == *"release.sh: Garim-0.1.0-macos-arm64.zip in --out is not the file this run built; it is left as it is and is not to be uploaded; delete it before running again"* ]] &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64.dmg)" <<<"$output" &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64.dmg.sha256)" <<<"$output" && left_clean && ok=1
report an_update_file_that_differs_in_out_leaves_nothing_of_the_run $ok "status $status: $output"

acting_run unreadable 4 lock
locked=$tmp/out/unreadable/Garim-0.1.0-macos-arm64.zip.sha256
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.zip.sha256 &&
    $output == *"release.sh: Garim-0.1.0-macos-arm64.zip.sha256 in --out could not be read; it is left as it is and is not to be uploaded; delete it before running again"* ]] &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64.zip)" <<<"$output" && left_clean && ok=1
[[ ! -e $locked ]] || chmod 644 "$locked"
report a_file_the_clean_up_cannot_read_does_not_stop_it $ok "status $status: $output"

mkdir -p "$tmp/out/with space"
run_release space-in-out "$tmp/repo" "${signed[@]}" --out "$tmp/out/with space"
out_dir="$tmp/out/with space"
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report an_out_directory_with_a_space_in_its_name $ok "status $status: $output"

# ---- the unsigned paths -------------------------------------------------------

run_release unsigned-at-tag "$tmp/repo" "${unsigned[@]}"
unsigned_at_tag_output=$output unsigned_at_tag_transcript=$transcript unsigned_at_tag_side=$side
ok=0
[[ $status == 0 && -z $(lines '(security|codesign|xcrun|spctl|sign\.sh|gh) ') &&
    $(lines check-bundle.sh) == *"check-bundle.sh <WORK>/mnt/Garim.app "* &&
    $output == *"UNSIGNED: not for distribution" ]] && left_clean && ok=1
report the_unsigned_path_never_signs_and_checks_the_mounted_app $ok "status $status"
ok=0
check_lines_say 1 && source_line_is "$url v0.1.0" &&
    [[ $output == "release.sh: unsigned image of v0.1.0 (HEAD is at its tag)"* && $output != *"not a release"* ]] && ok=1
report the_unsigned_path_at_the_tag_checks_with_release_and_names_the_tag $ok
names=$(lines 'hdiutil create')
image_in_out Garim-0.1.0-macos-arm64-unsigned.dmg && [[ $names == *"-volname Garim\ 0.1.0\ unsigned "* ]] &&
    at_tag_named=1 || at_tag_named=0

run_release unsigned-off-tag "$tmp/repo-before" "${unsigned[@]}"
head=$(git -C "$tmp/repo-before" rev-parse HEAD)
not_a_release="release.sh: not at tag v0.1.0: this image is not a release"
ok=0
[[ $status == 0 ]] && check_lines_say 0 && [[ $(lines cmake) == *" -DGARIM_SOURCE=$url\\ <SHA>" ]] &&
    [[ $output == "release.sh: unsigned image of commit $head (HEAD is not at the tag v0.1.0): not a release"$'\n'"$not_a_release"* &&
        $output == *"not a release: its bundle names commit $head, not a tag"$'\n'"$not_a_release" ]] && ok=1
report the_unsigned_path_off_the_tag_checks_without_release_and_names_the_commit $ok "status $status"
ok=0
((at_tag_named)) && image_in_out "Garim-0.1.0-macos-arm64-unsigned-${head:0:12}.dmg" &&
    [[ $(lines 'hdiutil create') == *"-volname Garim\ 0.1.0\ unsigned "* ]] && ok=1
report the_unsigned_images_are_not_named_like_the_release $ok "$(ls -A "$out_dir")"
ok=0
[[ $(ls -A "$tmp/out/unsigned-at-tag") == Garim-0.1.0-macos-arm64-unsigned.dmg &&
    $(ls -A "$tmp/out/unsigned-off-tag") == "Garim-0.1.0-macos-arm64-unsigned-${head:0:12}.dmg" &&
    $unsigned_at_tag_output != *.sha256* && $output != *.sha256* ]] && ok=1
report an_unsigned_run_writes_no_checksum_file $ok "$(ls -A "$tmp/out/unsigned-at-tag" "$tmp/out/unsigned-off-tag")"
ok=0
[[ $(grep -c '^check-bundle\.sh ' <<<"$unsigned_at_tag_transcript") == 2 && $(lines check-bundle.sh | grep -c .) == 2 &&
    $unsigned_at_tag_transcript != *--developer-team* && $(lines check-bundle.sh) != *--developer-team* ]] && ok=1
report the_bundle_check_demands_the_developer_team_never_when_unsigned $ok
# The check-bundle.sh stand-in saw no entry in either unsigned bundle.
ok=0
for s in "$unsigned_at_tag_side" "$side"; do
    [[ $(grep -c '^entry check-bundle\.sh [12]: none$' <<<"$s") == 2 && $(grep -c '^entry ' <<<"$s") == 2 ]] || continue
    ok=$((ok + 1))
done
[[ $ok == 2 && $(ls -A "$tmp/out/unsigned-at-tag" "$tmp/out/unsigned-off-tag") != *.zip* ]] && ok=1 || ok=0
report the_unsigned_forms_make_no_update_file_and_name_no_team $ok

rm -f "$tmp/state/mv-count"
extra_path=$tmp/acting-mv
STUB_MV_AT=1 STUB_MV_ACTION=term-after run_release unsigned-term-after-move "$tmp/repo" "${unsigned[@]}"
extra_path=""
ok=0
[[ $status == 143 && -z $(ls -A "$out_dir") ]] && left_clean &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64-unsigned.dmg)" <<<"$output" && ok=1
report a_term_after_the_unsigned_images_move_leaves_nothing_of_the_run $ok "status $status: $output"

# ---- the unsigned form that hands its bundle to a signing run -------------------

for_signing=(--unsigned --for-signing --third-party-licences "$page")
bundle_archive_name=Garim-0.1.0-macos-arm64-unsigned-bundle.zip
run_release for-signing "$tmp/repo" "${for_signing[@]}"
bundle_archive=$tmp/out/for-signing/$bundle_archive_name
ok=0
if [[ $status == 0 && -f $bundle_archive ]]; then
    archive_lines=$bundle_archive_name$'\n'"size $(stat -f %z "$bundle_archive") bytes"$'\n'"sha256 $(shasum -a 256 <"$bundle_archive" | cut -c1-64)"
    [[ -f $out_dir/Garim-0.1.0-macos-arm64-unsigned.dmg && -f $out_dir/$bundle_archive_name &&
        $(find "$out_dir" -mindepth 1 | wc -l | tr -d ' ') == 2 &&
        $(tail -n 7 <<<"$output" | head -n 1) == Garim-0.1.0-macos-arm64-unsigned.dmg &&
        $(tail -n 4 <<<"$output") == "$archive_lines"$'\n'"UNSIGNED: not for distribution" &&
        $(ls -A "$tmp/out/unsigned-at-tag") != *bundle* ]] && left_clean && ok=1
fi
report for_signing_leaves_the_bundle_archive $ok "status $status: $(ls -A "$out_dir")"
run_release for-signing-off-tag "$tmp/repo-before" "${for_signing[@]}"
head=$(git -C "$tmp/repo-before" rev-parse HEAD)
ok=0
[[ $status == 0 && -f $out_dir/Garim-0.1.0-macos-arm64-unsigned-${head:0:12}.dmg &&
    -f $out_dir/Garim-0.1.0-macos-arm64-unsigned-bundle-${head:0:12}.zip &&
    $(find "$out_dir" -mindepth 1 | wc -l | tr -d ' ') == 2 ]] &&
    left_clean && ok=1
report for_signing_off_the_tag_names_the_archive_by_the_commit $ok "status $status: $(ls -A "$out_dir")"

# The archive, unpacked as the signing run unpacks it, is the image's app.
mkdir -p "$tmp/archive-check/unpacked" "$tmp/archive-check/image"
ok=0
if [[ -f $bundle_archive ]]; then
    /usr/bin/ditto -x -k "$bundle_archive" "$tmp/archive-check/unpacked"
    tar -xf "$tmp/out/for-signing/Garim-0.1.0-macos-arm64-unsigned.dmg" -C "$tmp/archive-check/image"
    unpacked_app=$tmp/archive-check/unpacked/Garim.app
    archive_listing=$(zipinfo -1 "$bundle_archive")
    diff -r "$unpacked_app" "$tmp/archive-check/image/Garim.app" >/dev/null &&
        [[ -x $unpacked_app/Contents/MacOS/Garim &&
            -x $unpacked_app/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/MacOS/$extension_name ]] &&
        ! grep -qE '(^|/)(\._|__MACOSX)' <<<"$archive_listing" &&
        ! plutil -extract GarimDeveloperTeam raw -o - "$unpacked_app/Contents/Info.plist" >/dev/null 2>&1 && ok=1
fi
report the_archive_is_the_bundle_in_the_image $ok

# The build stand-in gives one file an attribute; the archive carries none
# of it (ditto --norsrc --noextattr --noqtn).
STUB_BUILD_XATTR=com.example.x run_release for-signing-xattr "$tmp/repo" "${for_signing[@]}"
mkdir "$tmp/archive-check/xattr"
ok=0
if [[ $status == 0 && -f $out_dir/$bundle_archive_name ]]; then
    /usr/bin/ditto -x -k "$out_dir/$bundle_archive_name" "$tmp/archive-check/xattr"
    [[ -f $tmp/archive-check/xattr/Garim.app/Contents/Resources/Garim.icns &&
        $(xattr -rs "$tmp/archive-check/xattr") != *com.example.x* ]] && ok=1
fi
report the_archive_carries_no_extended_attribute $ok "status $status"

# A failure, a signal and a take-back take the archive back like the image.
STUB_CHECK_FAILS_ON=/mnt/ run_release for-signing-failing-mounted "$tmp/repo" "${for_signing[@]}"
ok=0
[[ $status == 1 && -z $(ls -A "$out_dir") ]] && left_clean && ok=1
report for_signing_a_failure_while_mounted_leaves_nothing $ok "status $status"
STUB_SIGNAL_ON=/mnt/ STUB_SIGNAL=TERM run_release for-signing-terminated "$tmp/repo" "${for_signing[@]}"
ok=0
signalled TERM 143 && ok=1
report for_signing_a_terminated_run_leaves_nothing $ok "status $status"
rm -f "$tmp/state/mv-count"
extra_path=$tmp/acting-mv
STUB_MV_AT=2 STUB_MV_ACTION=term-after run_release for-signing-term-after-move "$tmp/repo" "${for_signing[@]}"
extra_path=""
ok=0
[[ $status == 143 && -z $(ls -A "$out_dir") ]] && left_clean &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64-unsigned.dmg)" <<<"$output" &&
    grep -qxF "$(removed_line "$bundle_archive_name")" <<<"$output" && ok=1
report for_signing_a_term_after_the_archives_move_takes_both_back $ok "status $status: $output"
rm -f "$tmp/state/mv-count"
extra_path=$tmp/acting-mv
STUB_MV_AT=1 STUB_MV_ACTION=term-after run_release for-signing-term-after-image "$tmp/repo" "${for_signing[@]}"
extra_path=""
ok=0
[[ $status == 143 && -z $(ls -A "$out_dir") ]] && left_clean &&
    grep -qxF "$(removed_line Garim-0.1.0-macos-arm64-unsigned.dmg)" <<<"$output" &&
    [[ $output != *"$bundle_archive_name"* ]] && ok=1
report for_signing_a_term_after_the_images_move_takes_the_image_back $ok "status $status: $output"
STUB_SIGNAL_ON=/mnt/ STUB_SIGNAL=HUP run_release for-signing-hung-up "$tmp/repo" "${for_signing[@]}"
ok=0
signalled HUP 129 && ok=1
report for_signing_a_hangup_leaves_nothing $ok "status $status"
STUB_APPEAR=$bundle_archive_name run_release for-signing-appearing "$tmp/repo" "${for_signing[@]}"
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == "$bundle_archive_name" && $(cat "$out_dir/$bundle_archive_name") == appeared &&
    $output == *"$bundle_archive_name appeared in --out during the run"* ]] && left_clean && ok=1
report for_signing_an_archive_that_appears_in_out_during_the_run_is_not_overwritten $ok "status $status: $output"

# ---- signing a bundle built elsewhere (--sign-bundle) ---------------------------

# The archive the for-signing case left, with the hash it printed.
bundle_hex=$(shasum -a 256 <"$bundle_archive" 2>/dev/null | cut -c1-64 || true)
sign_bundle=(--sign-bundle "$bundle_archive" --bundle-sha256 "$bundle_hex" "${signed[@]}")
built_elsewhere="release.sh: signing a bundle built elsewhere: its origin is the caller's word"
# stderr apart from stdout, for its first and last line.
rm -f "$tmp/state/stderr"
# shellcheck disable=SC2016 # expanded by the inner bash
runner=(/bin/bash -c 'exec "$0" "$@" 2>"$STUB_STATE/stderr"')
run_release sign-bundle "$tmp/repo" "${sign_bundle[@]}"
runner=()
sign_bundle_stderr=$(cat "$tmp/state/stderr" 2>/dev/null || true)
golden=$(tr -d '\r' <"$scripts/tests/release-sign-bundle-commands.golden")
ok=0
[[ $status == 0 && $transcript == "$golden" ]] && ok=1
report sign_bundle_runs_the_designed_commands $ok \
    "status $status; diff: $(diff <(printf '%s\n' "$golden") <(printf '%s\n' "$transcript") || true); stderr: $sign_bundle_stderr"
ok=0
[[ $status == 0 && -n $transcript && -z $(lines '(cargo|rustup|python3|cmake|xcodebuild|gh) ') ]] && ok=1
report sign_bundle_builds_nothing $ok "status $status"
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg &&
    [[ $(tail -n 9 <<<"$output") =~ $nine && $(head -n 1 <<<"$output") == "release.sh: signed release of v0.1.0 (HEAD is at its tag)" &&
        $output != *"Cargo configuration"* && $output != *"Rust toolchain"* &&
        $(head -n 1 <<<"$sign_bundle_stderr") == "$built_elsewhere" &&
        $(tail -n 1 <<<"$sign_bundle_stderr") == "$built_elsewhere" ]] && left_clean && ok=1
report sign_bundle_leaves_what_the_one_run_leaves $ok "status $status: $(ls -A "$out_dir")"

run_release sign-bundle-keychain "$tmp/repo" "${sign_bundle[@]}" --keychain "$keychain"
expected=$(tr -d '\r' <"$scripts/tests/release-sign-bundle-commands.golden" | sed \
    -e 's#^security find-identity -v -p codesigning$#& <KEYCHAIN>#' \
    -e 's#^sign\.sh --host #&--keychain <KEYCHAIN> #' \
    -e 's#^\(xcrun notarytool submit .* --keychain-profile fixture-notary\) #\1 --keychain <KEYCHAIN> #' \
    -e 's#^codesign --sign <IDENTITY> #&--keychain <KEYCHAIN> #')
ok=0
[[ $status == 0 && $(grep -c '<KEYCHAIN>' <<<"$expected") == 5 && $transcript == "$expected" ]] && ok=1
report sign_bundle_a_keychain_reaches_every_command_that_uses_a_key $ok \
    "status $status; diff: $(diff <(printf '%s\n' "$expected") <(printf '%s\n' "$transcript") || true)"

# A wrong hash: nothing reaches a keychain, and nothing is unpacked (a
# recording zipinfo, first on PATH, is never called).
mkdir "$tmp/recording-zipinfo"
printf '#!/bin/bash\necho called >>"$STUB_STATE/zipinfo-called"\nexec /usr/bin/zipinfo "$@"\n' \
    >"$tmp/recording-zipinfo/zipinfo"
chmod +x "$tmp/recording-zipinfo/zipinfo"
rm -f "$tmp/state/zipinfo-called"
extra_path=$tmp/recording-zipinfo
run_release sign-bundle-wrong-hash "$tmp/repo" --sign-bundle "$bundle_archive" \
    --bundle-sha256 "$(printf '%064d' 0)" "${signed[@]}"
extra_path=""
ok=0
failed_empty && [[ $output == *"release.sh: the bundle archive is not the one the build made"* &&
    -z $(lines '(security|codesign|xcrun) ') && ! -e $tmp/state/zipinfo-called ]] && ok=1
report sign_bundle_refuses_a_wrong_hash $ok "status $status: $output"
# The control: with the same stand-ins first on PATH, a good run calls
# zipinfo and makes <WORK>/signing.
rm -f "$tmp/state/zipinfo-called" "$tmp/state/mkdir-log"
extra_path=$tmp/recording-zipinfo:$tmp/recording-mkdir
run_release sign-bundle-recorded "$tmp/repo" "${sign_bundle[@]}"
extra_path=""
ok=0
[[ $status == 0 && -e $tmp/state/zipinfo-called ]] && grep -q '/signing$' "$tmp/state/mkdir-log" && ok=1
report sign_bundle_the_recording_stand_ins_see_a_good_run $ok "status $status"

# Archives made here from the fixture app, each wrong in one way; each is
# given with its true hash.
# crafted <name>: a copy of the fixture app at $tmp/craft/<name>/Garim.app.
crafted() {
    mkdir -p "$tmp/craft/$1"
    cp -R "$fixture_app" "$tmp/craft/$1/Garim.app"
}
# sign_crafted <case> <archive> <text>: the signing form on the archive
# fails with <text>, signs nothing and leaves nothing.
sign_crafted() {
    local hex
    hex=$(shasum -a 256 <"$2" | cut -c1-64)
    run_release "$1" "$tmp/repo" --sign-bundle "$2" --bundle-sha256 "$hex" "${signed[@]}"
    local ok=0
    failed_empty && [[ $output == *"$3"* && -z $(lines '(cargo|xcodebuild|sign\.sh|codesign) ') ]] && ok=1
    report "$1" $ok "status $status: $output"
}
mkdir "$tmp/archives"
mkdir -p "$tmp/craft/outside"
cp -R "$fixture_app" "$tmp/craft/outside/Other.app"
/usr/bin/ditto -c -k --keepParent "$tmp/craft/outside/Other.app" "$tmp/archives/outside.zip"
sign_crafted sign_bundle_refuses_an_entry_outside_the_app "$tmp/archives/outside.zip" \
    "release.sh: the bundle archive holds an entry outside Garim.app"
crafted second
echo extra >"$tmp/craft/second/extra.txt"
/usr/bin/ditto -c -k "$tmp/craft/second" "$tmp/archives/second.zip"
sign_crafted sign_bundle_refuses_a_second_top_level_entry "$tmp/archives/second.zip" \
    "release.sh: the bundle archive holds an entry outside Garim.app"
crafted quarantined
xattr -w com.apple.quarantine "0081;00000000;Safari;" "$tmp/craft/quarantined/Garim.app/Contents/Resources/Garim.icns"
/usr/bin/ditto -c -k --keepParent "$tmp/craft/quarantined/Garim.app" "$tmp/archives/quarantined.zip"
sign_crafted sign_bundle_refuses_a_quarantined_bundle "$tmp/archives/quarantined.zip" \
    "release.sh: the unpacked bundle archive carries a quarantine attribute"
crafted signed-already
mkdir "$tmp/craft/signed-already/Garim.app/Contents/_CodeSignature"
echo fixture >"$tmp/craft/signed-already/Garim.app/Contents/_CodeSignature/CodeResources"
/usr/bin/ditto -c -k --keepParent "$tmp/craft/signed-already/Garim.app" "$tmp/archives/signed-already.zip"
sign_crafted sign_bundle_refuses_a_signed_bundle "$tmp/archives/signed-already.zip" \
    "release.sh: the bundle is already signed"
crafted with-team
plutil -insert GarimDeveloperTeam -string "$fixture_team" "$tmp/craft/with-team/Garim.app/Contents/Info.plist"
/usr/bin/ditto -c -k --keepParent "$tmp/craft/with-team/Garim.app" "$tmp/archives/with-team.zip"
sign_crafted sign_bundle_refuses_a_bundle_that_names_a_team "$tmp/archives/with-team.zip" \
    "release.sh: the developer team could not be written into the host's Info.plist"
crafted extension-signed
extension_signature=$tmp/craft/extension-signed/Garim.app/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/_CodeSignature
mkdir "$extension_signature"
echo fixture >"$extension_signature/CodeResources"
/usr/bin/ditto -c -k --keepParent "$tmp/craft/extension-signed/Garim.app" "$tmp/archives/extension-signed.zip"
sign_crafted sign_bundle_refuses_a_bundle_whose_extension_is_signed "$tmp/archives/extension-signed.zip" \
    "release.sh: the bundle is already signed"
# The archive file itself quarantined (as a download is): ditto -x puts the
# attribute on what it unpacks, and the unpacked tree is refused.
cp "$bundle_archive" "$tmp/archives/quarantined-file.zip"
xattr -w com.apple.quarantine "0081;00000000;Safari;" "$tmp/archives/quarantined-file.zip"
sign_crafted sign_bundle_refuses_a_quarantined_archive_file "$tmp/archives/quarantined-file.zip" \
    "release.sh: the unpacked bundle archive carries a quarantine attribute"
# A link entry: refused before anything is unpacked (no <WORK>/signing made).
crafted with-link
ln -s Info.plist "$tmp/craft/with-link/Garim.app/Contents/fixture-link"
/usr/bin/ditto -c -k --keepParent "$tmp/craft/with-link/Garim.app" "$tmp/archives/with-link.zip"
rm -f "$tmp/state/mkdir-log"
extra_path=$tmp/recording-mkdir
run_release sign-bundle-link "$tmp/repo" --sign-bundle "$tmp/archives/with-link.zip" \
    --bundle-sha256 "$(shasum -a 256 <"$tmp/archives/with-link.zip" | cut -c1-64)" "${signed[@]}"
extra_path=""
ok=0
failed_empty && [[ $output == *"release.sh: the bundle archive holds an entry that is not a plain file or directory"* && -s $tmp/state/mkdir-log &&
    -z $(lines '(codesign|xcrun) ') ]] && ! grep -q '/signing$' "$tmp/state/mkdir-log" && ok=1
report sign_bundle_refuses_a_link_entry $ok "status $status: $output"
# A link entry marked as made on another host (version made by: 0, MS-DOS):
# zipinfo shows it with a DOS attribute string, not as a link, and it is
# refused all the same, before anything is unpacked.
python3 - "$tmp/archives/other-host.zip" <<'PYTHON'
import sys
import zipfile

with zipfile.ZipFile(sys.argv[1], "w") as archive:
    folder = zipfile.ZipInfo("Garim.app/")
    folder.create_system = 3
    folder.external_attr = (0o40755 << 16) | 0x10
    archive.writestr(folder, "")
    link = zipfile.ZipInfo("Garim.app/Contents/fixture-link")
    link.create_system = 0
    link.external_attr = 0o120777 << 16
    archive.writestr(link, "Info.plist")
PYTHON
rm -f "$tmp/state/mkdir-log"
extra_path=$tmp/recording-mkdir
run_release sign-bundle-other-host "$tmp/repo" --sign-bundle "$tmp/archives/other-host.zip" \
    --bundle-sha256 "$(shasum -a 256 <"$tmp/archives/other-host.zip" | cut -c1-64)" "${signed[@]}"
extra_path=""
ok=0
failed_empty && [[ $output == *"release.sh: the bundle archive holds an entry that is not a plain file or directory"* && -s $tmp/state/mkdir-log &&
    -z $(lines '(codesign|xcrun) ') ]] && ! grep -q '/signing$' "$tmp/state/mkdir-log" && ok=1
report sign_bundle_refuses_an_entry_from_another_host $ok "status $status: $output"

# The real check-bundle.sh: a bundle built at 0.1.0 is not signed as 0.2.0.
run_release real-for-signing "$tmp/repo-real-at" "${for_signing[@]}"
real_archive=$out_dir/$bundle_archive_name
real_hex=$(shasum -a 256 <"$real_archive" 2>/dev/null | cut -c1-64 || true)
run_release sign-bundle-other-version "$tmp/repo-real-next" --sign-bundle "$real_archive" \
    --bundle-sha256 "$real_hex" "${signed[@]}"
ok=0
failed_empty && [[ $output == *"check-bundle: version: Contents/Info.plist's CFBundleShortVersionString '0.1.0' is not the workspace version 0.2.0"* &&
    -z $(lines '(sign\.sh|codesign) ') ]] && ok=1
report sign_bundle_refuses_a_bundle_of_another_version $ok "status $status: $output"

# A failure, a signal and a take-back, as in the one-run form.
STUB_CHECK_FAILS_ON=/mnt/ run_release sign-bundle-failing-mounted "$tmp/repo" "${sign_bundle[@]}"
ok=0
failed_empty && ok=1
report sign_bundle_a_failure_while_mounted_leaves_nothing $ok "status $status"
STUB_SIGNAL_ON=/mnt/ STUB_SIGNAL=TERM run_release sign-bundle-terminated "$tmp/repo" "${sign_bundle[@]}"
ok=0
signalled TERM 143 && ok=1
report sign_bundle_a_terminated_run_leaves_nothing $ok "status $status"
rm -f "$tmp/state/mv-count"
extra_path=$tmp/acting-mv
STUB_MV_AT=4 STUB_MV_ACTION=term-after run_release sign-bundle-term-in-hand-over "$tmp/repo" "${sign_bundle[@]}"
extra_path=""
ok=0
[[ $status == 143 && -z $(ls -A "$out_dir") ]] && left_clean && ok=1
for f in Garim-0.1.0-macos-arm64.dmg Garim-0.1.0-macos-arm64.dmg.sha256 Garim-0.1.0-macos-arm64.zip \
    Garim-0.1.0-macos-arm64.zip.sha256; do
    grep -qxF "$(removed_line "$f")" <<<"$output" || ok=0
done
report sign_bundle_a_term_during_the_hand_over_leaves_nothing $ok "status $status: $output"
STUB_SIGNAL_ON=/mnt/ STUB_SIGNAL=HUP run_release sign-bundle-hung-up "$tmp/repo" "${sign_bundle[@]}"
ok=0
signalled HUP 129 && ok=1
report sign_bundle_a_hangup_leaves_nothing $ok "status $status"
STUB_APPEAR=Garim-0.1.0-macos-arm64.dmg run_release sign-bundle-appearing "$tmp/repo" "${sign_bundle[@]}"
ok=0
[[ $status == 1 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.dmg &&
    $(cat "$out_dir/Garim-0.1.0-macos-arm64.dmg") == appeared &&
    $output == *"appeared in --out during the run"* ]] && left_clean && ok=1
report sign_bundle_an_image_that_appears_in_out_during_the_run_is_not_overwritten $ok "status $status"
STUB_NOTARY_STATUS=Invalid run_release sign-bundle-rejected "$tmp/repo" "${sign_bundle[@]}"
ok=0
failed_empty && [[ $output == *"notarisation was not accepted"* && -z $(lines 'xcrun stapler') ]] && ok=1
report sign_bundle_a_rejected_notarisation_leaves_nothing $ok "status $status"

# ---- the profile date: five years ahead of today, and passed to sign.sh ------

# five_years <case> <today> <want status> <repo> [arguments...]: release.sh
# with today's stand-in at <today>; a refusal names the date, leaves nothing,
# and its transcript is the date stand-in's one line: before the check
# release.sh runs only tools no stand-in records (git, shasum, the readers),
# so anything else recorded (rustup, gh, security, a build command) would
# be a step taken before the check.
five_year_sentence="the installed camera extension's profile ends on"
five_years() {
    local name=$1 today=$2 want=$3 ok=0
    shift 3
    STUB_TODAY=$today run_release "${name//[^A-Za-z0-9_-]/_}" "$@"
    if ((want == 0)); then
        [[ $status == 0 && -n $(lines 'date -u \+%Y-%m-%d$') ]] && ok=1
    else
        [[ $status == "$want" && $output == *"$five_year_sentence"*": raise the extension's version with a new profile"* &&
            $transcript == 'date -u +%Y-%m-%d' && -z $(ls -A "$out_dir") ]] && left_clean && ok=1
    fi
    report "$name" $ok "status $status: $output"
}
# The fixture's recorded date is 2099-12-31: five years to the day from
# 2094-12-31; a day later it is nearer.
five_years five_years_to_the_day_passes 2094-12-31 0 "$tmp/repo" "${unsigned[@]}"
five_years a_day_short_of_five_years_is_refused 2095-01-01 1 "$tmp/repo" "${unsigned[@]}"
five_years "a_leap_day_today (2033-02-28 refused)" 2028-02-29 1 "$tmp/repo-leap-28" "${unsigned[@]}"
five_years "a_leap_day_today (2033-03-01 passes)" 2028-02-29 0 "$tmp/repo-leap-01" "${unsigned[@]}"
five_years form_b_makes_the_five_year_check 2095-01-01 1 "$tmp/repo" "${for_signing[@]}"
five_years form_d_makes_the_five_year_check 2095-01-01 1 "$tmp/repo" "${signed[@]}"

# A date tool that prints no date, or fails: one sentence, and nothing is
# compared or built; the unusable answer is not echoed.
STUB_TODAY=garbage run_release date-garbage "$tmp/repo" "${unsigned[@]}"
ok=0
[[ $status == 1 && $output == *"release.sh: today's date could not be read"* && $output != *garbage* &&
    -z $(lines cargo) ]] && left_clean && ok=1
report a_date_tool_that_prints_no_date_is_refused $ok "status $status: $output"
STUB_FAILS="date" run_release date-fails "$tmp/repo" "${unsigned[@]}"
ok=0
[[ $status == 1 && $output == *"release.sh: today's date could not be read"* && -z $(lines cargo) ]] && left_clean && ok=1
report a_date_tool_that_fails_is_refused $ok "status $status: $output"

# Form C builds nothing and makes no such check (its archive came from a
# form that did): with today five years too late it still signs, and never
# asks for the date.
STUB_TODAY=2095-01-01 run_release form-c-no-check "$tmp/repo" "${sign_bundle[@]}"
ok=0
[[ $status == 0 && -z $(lines date) && -n $(lines sign.sh) ]] && ok=1
report form_c_makes_no_five_year_check $ok "status $status: $output"

# Both forms that sign pass the recorded date to sign.sh.
run_release passed-d "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 0 && $(lines sign.sh) == "sign.sh --host --extension-profile-not-before 2099-12-31 "* ]] && ok=1
report "the_recorded_date_is_passed_to_sign (form D)" $ok "status $status: $(lines sign.sh)"
run_release passed-c "$tmp/repo-leap-01" --sign-bundle "$bundle_archive" --bundle-sha256 "$bundle_hex" "${signed[@]}"
ok=0
[[ $status == 0 && $(lines sign.sh) == "sign.sh --host --extension-profile-not-before 2033-03-01 "* ]] && ok=1
report "the_recorded_date_is_passed_to_sign (form C)" $ok "status $status: $(lines sign.sh)"

# The refusal of an existing checksum file is the signed form's only.
mkdir -p "$tmp/out/unsigned-stray-sum"
printf 'stray\n' >"$tmp/out/unsigned-stray-sum/Garim-0.1.0-macos-arm64-unsigned.dmg.sha256"
run_release unsigned-stray-sum "$tmp/repo" "${unsigned[@]}"
ok=0
[[ $status == 0 && $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64-unsigned.dmg$'\n'Garim-0.1.0-macos-arm64-unsigned.dmg.sha256 &&
    $(cat "$out_dir/Garim-0.1.0-macos-arm64-unsigned.dmg.sha256") == stray ]] && left_clean && ok=1
report an_unsigned_run_accepts_an_existing_checksum_file_in_out $ok "status $status: $output"

STUB_NO_PAGE=1 run_release no-page "$tmp/repo-before" "${unsigned[@]}"
ok=0
[[ $status == 1 && $output == *"the bundle carries no licence page"* && -z $(ls -A "$out_dir") ]] && left_clean && ok=1
report an_unsigned_image_off_the_tag_without_a_page_fails $ok "status $status"

STUB_NO_SOURCE=1 run_release no-source "$tmp/repo-before" "${unsigned[@]}"
ok=0
[[ $status == 1 && $output == *"the bundle does not say where its source is"* && -z $(ls -A "$out_dir") ]] &&
    left_clean && ok=1
report an_unsigned_image_off_the_tag_without_source_fails $ok "status $status"

STUB_BUILD_NUMBER=7 run_release build-number "$tmp/repo-before" "${unsigned[@]}"
ok=0
[[ $status == 1 && $output == *"Contents/Info.plist's CFBundleVersion is not 0.1.0"* && -z $(ls -A "$out_dir") ]] &&
    left_clean && ok=1
report an_unsigned_image_off_the_tag_with_another_build_number_fails $ok "status $status"

STUB_EXTENSION_AS_HOST=1 run_release extension-as-host "$tmp/repo-before" "${unsigned[@]}"
ok=0
[[ $status == 1 &&
    $output == *"me.netwalk.garim.camera-extension.systemextension/Contents/Info.plist's CFBundleVersion is not 1.0.0"* &&
    $output != *"Contents/Info.plist's CFBundleVersion is not 0.1.0"* && -z $(ls -A "$out_dir") ]] && left_clean && ok=1
report an_unsigned_image_off_the_tag_whose_extension_carries_the_workspace_version_fails $ok "status $status"

run_release zero "$tmp/repo-zero" "${unsigned[@]}"
head=$(git -C "$tmp/repo-zero" rev-parse HEAD)
ok=0
[[ $status == 0 ]] && image_in_out "Garim-0.0.0-macos-arm64-unsigned-${head:0:12}.dmg" && ok=1
report the_unsigned_path_runs_at_0_0_0_without_a_tag $ok "status $status"

# The real check-bundle.sh, not the stand-in: the commit form that an
# unsigned image off the tag carries passes the call release.sh makes, and
# fails a release check.
run_release real-check "$tmp/repo-real" "${unsigned[@]}"
ok=0
if [[ $status == 0 ]]; then
    commit_app=$tmp/commit-form/Garim.app
    mkdir -p "$tmp/commit-form"
    cp -R "$fixture_app" "$commit_app"
    cp "$page" "$commit_app/Contents/Resources/licenses/"
    printf '%s %s\n' "$url" "$(git -C "$tmp/repo-real" rev-parse HEAD)" >"$commit_app/Contents/Resources/licenses/SOURCE.txt"
    check=(--manifest "$tmp/repo-real/models/MANIFEST.toml" --workspace-manifest "$tmp/repo-real/Cargo.toml"
        --extension-version "$tmp/repo-real/platform/macos/CameraExtension/VERSION")
    plain=0 release=0
    "$scripts/check-bundle.sh" "$commit_app" "${check[@]}" >/dev/null 2>&1 || plain=$?
    release_out=$("$scripts/check-bundle.sh" "$commit_app" "${check[@]}" --release 2>&1) || release=$?
    [[ $plain == 0 && $release == 1 && $release_out == *"SOURCE.txt is not one line"* ]] && ok=1
fi
report the_real_check_takes_the_commit_form_only_without_release $ok "status $status"

# The real check-bundle.sh at the tag: the tag form passes --release, on the
# built bundle and on the mounted one.
run_release real-check-at-tag "$tmp/repo-real-at" "${unsigned[@]}"
ok=0
[[ $status == 0 ]] && image_in_out Garim-0.1.0-macos-arm64-unsigned.dmg && ok=1
report the_real_check_takes_the_tag_form_with_release $ok "status $status"

# The real check-bundle.sh with --developer-team required accepts the entry
# release.sh writes, on the built bundle and on the mounted one.
run_release real-check-signed "$tmp/repo-real-at" "${signed[@]}"
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report the_entry_release_writes_passes_the_real_bundle_check $ok "status $status: $output"

# ---- refusals: nothing is built ---------------------------------------------------

# refused_before_signing <case> <status> <text> <repo> [arguments...]: as
# refused, and no security, codesign or xcrun line was recorded.
refused_before_signing() {
    local name=$1 want=$2 text=$3
    shift 3
    run_release "$name" "$@"
    local ok=0
    [[ $status == "$want" && $output == *"$text"* && -z $(lines cargo) && -z $(lines '(security|codesign|xcrun) ') &&
        -z $(ls -A "$out_dir") ]] && left_clean && ok=1
    report "$name" $ok "status $status"
}
# refused <case> <status> <text> <repo> [arguments...]
refused() {
    local name=$1 want=$2 text=$3
    shift 3
    run_release "$name" "$@"
    local ok=0
    [[ $status == "$want" && $output == *"$text"* && -z $(lines cargo) && -z $(ls -A "$out_dir") ]] &&
        left_clean && ok=1
    report "$name" $ok "status $status"
}
touch "$tmp/repo/untracked"
refused a_dirty_tree_is_refused 1 "changes or untracked files" "$tmp/repo" "${signed[@]}"
rm "$tmp/repo/untracked"
git -C "$tmp/repo" update-index --skip-worktree Cargo.toml
refused a_skip_worktree_change_is_refused 1 "skip-worktree or assume-unchanged" "$tmp/repo" "${signed[@]}"
git -C "$tmp/repo" update-index --no-skip-worktree Cargo.toml
extra_path=$tmp/failing-git
refused a_failing_git_status_is_refused 1 "git status failed" "$tmp/repo" "${signed[@]}"
extra_path=""
refused no_tag_at_head_is_refused 1 "HEAD is not the commit of the tag v0.1.0" "$tmp/repo-before" "${signed[@]}"
refused a_tag_other_than_the_version_is_refused 1 "HEAD is not the commit of the tag v0.1.0" "$tmp/repo-other" "${signed[@]}"
stale="the camera extension's inputs changed without its version: see platform/macos/CameraExtension/VERSION"
refused a_stale_extension_version_is_refused_signed 1 "$stale" "$tmp/repo-stale-at" "${signed[@]}"
refused a_stale_extension_version_is_refused_unsigned_at_the_tag 1 "$stale" "$tmp/repo-stale-at" "${unsigned[@]}"
refused a_stale_extension_version_is_refused_unsigned_off_the_tag 1 "$stale" "$tmp/repo-stale-before" \
    "${unsigned[@]}"
refused version_0_0_0_is_refused_when_signing 1 "version 0.0.0 is not released" "$tmp/repo-zero" "${signed[@]}"
refused a_release_takes_no_licence_page_option 64 "--third-party-licences is for --unsigned" "$tmp/repo" \
    "${signed[@]}" --third-party-licences "$page"
refused a_missing_licence_page_is_refused 64 "not a regular non-empty file" "$tmp/repo" \
    --unsigned --third-party-licences "$tmp/page/missing.html"
refused a_licence_page_inside_the_checkout_is_refused 64 "inside the checkout" "$tmp/repo" \
    --unsigned --third-party-licences "$tmp/repo/Cargo.toml"
ln -s "$tmp/repo" "$tmp/link-into-repo"
refused a_path_through_a_link_into_the_checkout_is_inside 64 "inside the checkout" "$tmp/repo" \
    --unsigned --third-party-licences "$tmp/link-into-repo/Cargo.toml"
ln -s "$tmp/repo/Cargo.toml" "$tmp/page/link-to-a-file-inside.html"
refused a_page_that_is_a_link_to_a_file_inside_is_refused 64 "inside the checkout" "$tmp/repo" \
    --unsigned --third-party-licences "$tmp/page/link-to-a-file-inside.html"
refused an_out_directory_inside_the_checkout_is_refused 64 "--out lies inside the checkout" "$tmp/repo" \
    "${signed[@]}" --out "$tmp/repo/platform"
mkdir -p "$tmp/out/existing"
printf 'old\n' >"$tmp/out/existing/Garim-0.1.0-macos-arm64.dmg"
run_release existing "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 64 && -z $(lines cargo) && $(cat "$tmp/out/existing/Garim-0.1.0-macos-arm64.dmg") == old ]] &&
    left_clean && ok=1
report an_existing_image_in_out_is_refused $ok "status $status"
mkdir -p "$tmp/out/existing-sum"
printf 'old sum\n' >"$tmp/out/existing-sum/Garim-0.1.0-macos-arm64.dmg.sha256"
run_release existing-sum "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 64 && -z $(lines cargo) && $(cat "$tmp/out/existing-sum/Garim-0.1.0-macos-arm64.dmg.sha256") == "old sum" &&
    $(ls -A "$out_dir") == Garim-0.1.0-macos-arm64.dmg.sha256 && $output == *".sha256 exists; it is not overwritten"* ]] &&
    left_clean && ok=1
report an_existing_checksum_file_is_refused_before_anything_is_built $ok "status $status: $output"
# refused_existing <case> <file> <arguments...>: <file> already in --out
# refuses a run before anything is recorded, and is left as it was.
refused_existing() {
    local name=$1 file=$2
    shift 2
    mkdir -p "$tmp/out/$name"
    printf 'old\n' >"$tmp/out/$name/$file"
    run_release "$name" "$tmp/repo" "$@"
    set -- "$name" "$file"
    local ok=0
    [[ $status == 64 && -z $transcript && $(ls -A "$out_dir") == "$2" && $(cat "$out_dir/$2") == old &&
        $output == *"$out_dir/$2 exists; it is not overwritten"* ]] && left_clean && ok=1
    report "$1" $ok "status $status: $output"
}
refused_existing an_update_file_already_in_out_is_refused Garim-0.1.0-macos-arm64.zip "${signed[@]}"
refused_existing its_checksum_already_in_out_is_refused Garim-0.1.0-macos-arm64.zip.sha256 "${signed[@]}"
refused_existing for_signing_refuses_an_existing_archive_name "$bundle_archive_name" "${for_signing[@]}"
refused for_signing_with_a_keychain_is_refused 64 "--keychain is for the signed form" "$tmp/repo" \
    "${for_signing[@]}" --keychain "$keychain"
refused sign_bundle_with_unsigned_is_refused 64 "--sign-bundle takes no --unsigned" "$tmp/repo" \
    "${unsigned[@]}" --sign-bundle "$bundle_archive" --bundle-sha256 "$bundle_hex"
refused sign_bundle_with_a_licence_page_is_refused 64 "--sign-bundle takes no licence page" "$tmp/repo" \
    "${sign_bundle[@]}" --third-party-licences "$page"
refused sign_bundle_without_a_hash_is_refused 64 "--sign-bundle needs --bundle-sha256" "$tmp/repo" \
    --sign-bundle "$bundle_archive" "${signed[@]}"
refused a_hash_without_sign_bundle_is_refused 64 "--bundle-sha256 is for --sign-bundle" "$tmp/repo" \
    --bundle-sha256 "$bundle_hex" "${signed[@]}"
upper_hex=$(tr 'a-f' 'A-F' <<<"$bundle_hex")
refused a_hash_that_is_not_lower_case_hex_is_refused 64 "--bundle-sha256 is not 64 lower-case hex digits" "$tmp/repo" \
    --sign-bundle "$bundle_archive" --bundle-sha256 "$upper_hex" "${signed[@]}"
refused a_short_hash_is_refused 64 "--bundle-sha256 is not 64 lower-case hex digits" "$tmp/repo" \
    --sign-bundle "$bundle_archive" --bundle-sha256 "${bundle_hex:0:63}" "${signed[@]}"
ln -s "$bundle_archive" "$tmp/archives/link.zip"
refused a_bundle_archive_that_is_a_link_is_refused 64 "--sign-bundle: a link is not taken" "$tmp/repo" \
    --sign-bundle "$tmp/archives/link.zip" --bundle-sha256 "$bundle_hex" "${signed[@]}"
: >"$tmp/archives/empty.zip"
refused an_empty_bundle_archive_is_refused 64 "--sign-bundle: not a regular non-empty file" "$tmp/repo" \
    --sign-bundle "$tmp/archives/empty.zip" --bundle-sha256 "$bundle_hex" "${signed[@]}"
refused a_bundle_archive_inside_the_checkout_is_refused 64 "--sign-bundle lies inside the checkout" "$tmp/repo" \
    --sign-bundle "$tmp/repo/Cargo.toml" --bundle-sha256 "$bundle_hex" "${signed[@]}"
refused_before_signing sign_bundle_refuses_off_the_tag 1 "HEAD is not the commit of the tag v0.1.0" "$tmp/repo-before" \
    "${sign_bundle[@]}"
refused_before_signing sign_bundle_refuses_version_0_0_0 1 "version 0.0.0 is not released" "$tmp/repo-zero" "${sign_bundle[@]}"
touch "$tmp/repo/untracked"
refused_before_signing sign_bundle_refuses_a_checkout_with_a_change 1 "changes or untracked files" "$tmp/repo" "${sign_bundle[@]}"
rm "$tmp/repo/untracked"
refused for_signing_without_unsigned_is_refused 64 "--for-signing is for --unsigned" "$tmp/repo" \
    "${signed[@]}" --for-signing
extra_env=(CARGO_INCREMENTAL=0)
refused for_signing_refuses_a_rust_variable 1 "unset these variables before a release: CARGO_INCREMENTAL" "$tmp/repo" \
    "${for_signing[@]}"
extra_env=()
refused a_missing_profile_is_refused 64 "not a regular non-empty file" "$tmp/repo" \
    "${signed[@]}" --app-profile "$tmp/home/profiles/missing.provisionprofile"
refused a_missing_notary_profile_is_refused 64 "usage:" "$tmp/repo" \
    --app-profile "$tmp/home/profiles/app.provisionprofile" \
    --extension-profile "$tmp/home/profiles/extension.provisionprofile"
refused a_notary_profile_name_that_is_not_plain_is_refused 64 "not a usable notary profile name" "$tmp/repo" \
    "${signed[@]}" --notary-profile 'two words'
refused a_notary_profile_name_starting_with_a_dash_is_refused 64 "not a usable notary profile name" "$tmp/repo" \
    "${signed[@]}" --notary-profile -profile
refused unsigned_with_a_profile_is_refused 64 "--unsigned takes no profile" "$tmp/repo" \
    "${unsigned[@]}" --app-profile "$tmp/home/profiles/app.provisionprofile"
refused an_unknown_option_is_bad_usage 64 "usage:" "$tmp/repo" "${signed[@]}" --frobnicate
refused unsigned_with_a_keychain_is_refused 64 "--keychain is for the signed form" "$tmp/repo" \
    "${unsigned[@]}" --keychain "$keychain"
refused a_keychain_that_is_no_file_is_refused 64 "--keychain: not a regular non-empty file" "$tmp/repo" \
    "${signed[@]}" --keychain "$tmp/home/missing.keychain-db"
refused a_keychain_inside_the_checkout_is_refused 64 "--keychain lies inside the checkout" "$tmp/repo" \
    "${signed[@]}" --keychain "$tmp/repo/Cargo.toml"
ln -s "$tmp/repo/Cargo.toml" "$tmp/home/linked.keychain-db"
refused a_keychain_linked_into_the_checkout_is_refused 64 "--keychain lies inside the checkout" "$tmp/repo" \
    "${signed[@]}" --keychain "$tmp/home/linked.keychain-db"
rm "$tmp/home/linked.keychain-db"
STUB_IDENTITIES=2 refused two_identities_are_refused_before_building 1 \
    "expected one Developer ID Application identity in the keychain, found 2" "$tmp/repo" "${signed[@]}"
# The look without -v is only for a count of none.
ok=0
grep -qx 'security find-identity -v -p codesigning' <<<"$transcript" &&
    ! grep -q '^security find-identity -p codesigning' <<<"$transcript" && ok=1
report two_identities_make_no_second_look $ok "$(lines security)"
STUB_IDENTITIES=0 refused no_identity_is_refused_before_building 1 \
    "expected one Developer ID Application identity in the keychain, found 0" "$tmp/repo" "${signed[@]}"

# refuses_variables <variable>...: each, set alone, refuses a signed release
# before anything is built, named and its value never printed.
refuses_variables() {
    local variable
    for variable in "$@"; do
        extra_env=("$variable=value-never-printed")
        run_release rust-flags "$tmp/repo" "${signed[@]}"
        rm -r "$out_dir"
        [[ $status == 1 && $output == *"unset these variables before a release: $variable"* &&
            $output != *value-never-printed* && -z $(lines cargo) ]] && left_clean || return 1
    done
}
ok=0
refuses_variables RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS \
    CARGO_TARGET_AARCH64_APPLE_DARWIN_RUSTFLAGS RUSTC_WRAPPER CARGO_PROFILE_RELEASE_DEBUG && ok=1
report a_signed_release_refuses_inherited_rust_flags $ok "status $status: $output"
ok=0
refuses_variables RUSTC_WORKSPACE_WRAPPER RUSTUP_TOOLCHAIN RUSTC RUSTDOCFLAGS MACOSX_DEPLOYMENT_TARGET \
    CARGO_BUILD_TARGET CARGO_INCREMENTAL __CARGO_FIX_PLZ && ok=1
report a_signed_release_refuses_rustc_workspace_wrapper_and_rustup_toolchain $ok "status $status: $output"
# What an ordinary shell here exports, and CARGO_HOME, are accepted.
mkdir "$tmp/cargo-home"
extra_env=(CARGO_HOME="$tmp/cargo-home" CARGO_TERM_COLOR=always CARGO_NET_RETRY=4 RUST_BACKTRACE=1
    RUSTUP_HOME="$tmp/rustup-home")
run_release ordinary-variables "$tmp/repo" "${signed[@]}"
extra_env=()
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report ordinary_cargo_and_rustup_variables_are_accepted $ok "status $status: $output"

# The configuration line: a file under HOME is named with ~, one above the
# checkout by its path.
mkdir -p "$tmp/home/.cargo"
echo '# fixture' >"$tmp/home/.cargo/config.toml"
run_release home-config "$tmp/repo" "${signed[@]}"
rm "$tmp/home/.cargo/config.toml"
ok=0
[[ $status == 0 && $output == *"cargo reads: ~/.cargo/config.toml"$'\n'* && $output != *"$tmp/home"* ]] && ok=1
report the_config_line_names_a_home_file_with_a_tilde $ok "status $status: $output"
mkdir "$tmp/.cargo"
echo '# fixture' >"$tmp/.cargo/config"
run_release above-config "$tmp/repo" "${signed[@]}"
rm "$tmp/.cargo/config"
ok=0
[[ $status == 0 && $output == *"cargo reads: $tmp/.cargo/config"$'\n'* ]] && ok=1
report a_config_above_the_checkout_is_named $ok "status $status: $output"

# Ignored paths: the build directories may be there, anything else hidden
# by an ignore rule is refused, by name.
mkdir -p "$tmp/repo/target/release" "$tmp/repo/platform/macos/build" "$tmp/repo/target/a b"
echo built >"$tmp/repo/target/release/left-over"
echo built >"$tmp/repo/target/a b/left over"
echo built >"$tmp/repo/platform/macos/build/left-over"
run_release ignored-build "$tmp/repo" "${signed[@]}"
ok=0
[[ $status == 0 ]] && release_in_out Garim-0.1.0-macos-arm64.dmg && ok=1
report ignored_build_directories_are_accepted $ok "status $status: $output"
cp "$tmp/repo/.git/info/exclude" "$tmp/exclude.saved"
echo '.cargo/config' >>"$tmp/repo/.git/info/exclude"
mkdir "$tmp/repo/.cargo"
echo '[build]' >"$tmp/repo/.cargo/config"
refused a_cargo_config_hidden_by_an_ignore_rule_is_refused 1 \
    "ignored paths outside the build directories: .cargo/config" "$tmp/repo" "${signed[@]}"
# The unsigned form (CI, a fresh checkout) does not look at ignored paths.
run_release unsigned-ignored "$tmp/repo" "${unsigned[@]}"
ok=0
[[ $status == 0 ]] && image_in_out Garim-0.1.0-macos-arm64-unsigned.dmg && ok=1
report the_unsigned_form_accepts_an_ignored_file $ok "status $status: $output"
refused_before_signing sign_bundle_refuses_a_checkout_with_an_ignored_path 1 \
    "ignored paths outside the build directories: .cargo/config" "$tmp/repo" "${sign_bundle[@]}"
refused for_signing_refuses_an_ignored_path 1 \
    "ignored paths outside the build directories: .cargo/config" "$tmp/repo" "${for_signing[@]}"
extra_env=(CARGO_INCREMENTAL=0)
run_release unsigned-tolerates-both "$tmp/repo" "${unsigned[@]}"
extra_env=()
ok=0
[[ $status == 0 ]] && image_in_out Garim-0.1.0-macos-arm64-unsigned.dmg && ok=1
report the_plain_unsigned_form_still_tolerates_both $ok "status $status: $output"
cp "$tmp/exclude.saved" "$tmp/repo/.git/info/exclude"
rm -r "$tmp/repo/.cargo"

# A file-system monitor that reports nothing changed would hide a change
# from a plain git status; release.sh asks git without it.
printf '#!/bin/bash\nprintf "fixture-token\\0"\n' >"$tmp/fsmonitor-hook"
chmod +x "$tmp/fsmonitor-hook"
git -C "$tmp/repo" config core.fsmonitor "$tmp/fsmonitor-hook"
git -C "$tmp/repo" config core.fsmonitorHookVersion 2
git -C "$tmp/repo" status --porcelain >/dev/null
echo '# changed' >>"$tmp/repo/models/MANIFEST.toml"
hidden=$(git -C "$tmp/repo" status --porcelain)
# The case proves something only where the hook does hide the change.
if [[ -z $hidden ]]; then
    refused a_change_hidden_by_fsmonitor_is_refused 1 "changes or untracked files" "$tmp/repo" "${signed[@]}"
else
    report a_change_hidden_by_fsmonitor_is_refused 0 \
        "the fixture's fsmonitor hook did not hide the change: the case proves nothing on this git ('$hidden')"
fi
git -C "$tmp/repo" config --unset core.fsmonitor
git -C "$tmp/repo" config --unset core.fsmonitorHookVersion
git -C "$tmp/repo" checkout -q -- models/MANIFEST.toml
mkdir "$tmp/repo/target/tmp"
extra_env=(TMPDIR="$tmp/repo/target/tmp")
refused a_tmpdir_inside_the_checkout_is_refused 64 "TMPDIR lies inside the checkout" "$tmp/repo" "${unsigned[@]}"
extra_env=()
rm -r "$tmp/repo/target" "$tmp/repo/platform/macos/build"

run_release sibling "$tmp/repo" "${unsigned[@]}" --third-party-licences "$tmp/repo2/THIRD_PARTY_LICENSES.html"
ok=0
[[ $status == 0 ]] && image_in_out Garim-0.1.0-macos-arm64-unsigned.dmg && ok=1
report a_sibling_directory_sharing_the_checkouts_prefix_is_not_inside $ok "status $status"

# The update file's name is set in exactly one line of release.sh, on its
# own (release.sh read by lines, a trailing CR dropped, leading blanks
# ignored).
count=0 value=""
while IFS= read -r line || [[ -n $line ]]; do
    line=${line%$'\r'}
    line=${line#"${line%%[![:space:]]*}"}
    [[ $line == zip_name=* ]] || continue
    count=$((count + 1))
    value=$line
done <"$scripts/release.sh"
want='^zip_name="?Garim-\$version-macos-arm64\.zip"?$'
ok=0
[[ $count == 1 && $value =~ $want ]] && ok=1
report release_sh_names_the_update_file_once $ok "$count line(s): $value"

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
