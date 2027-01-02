# SPDX-License-Identifier: GPL-3.0-or-later
# shellcheck shell=bash
# shellcheck disable=SC2034 # its values are read by the parts that source it
#
# The fixture of check-bundle.sh's tests, sourced by check-bundle-layout-test.sh,
# check-bundle-identity-test.sh and check-bundle-contents-test.sh; it holds no case.
# Each part builds it anew in a temporary directory named after the part.
#
# Builds a small GOOD Garim.app from synthetic parts: tiny C programs for
# the host, the runtime library and the extension, a fake model whose name
# and SHA-256 go into a fixture manifest in models/MANIFEST.toml's format,
# and one-line licence files. Each case copies the good bundle, breaks one
# thing, runs the check and asserts its exit status and the rule ids in its
# output. Nothing of the product is built or run, nothing is fetched.

set -euo pipefail

scripts=$(cd "$(dirname "$0")/.." && pwd)
check=$scripts/check-bundle.sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/$(basename "$0" .sh).XXXXXX")
# A case that makes a file unreadable restores it; chmod again in case it
# stopped half-way. Either step may fail without failing the run (its error
# still shows): a clean-up error is not a test result.
cleanup() {
    local final=$?
    chmod -R u+rwX "$tmp" || true
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
extension_name=me.netwalk.garim.camera-extension
model_name=fixture_model.onnx
landmark_name=fixture_landmarks.onnx
landmark_place=models/face_landmarks_detector
segmenter_name=fixture_segmenter.onnx
segmenter_place=models/selfie_segmenter_landscape
multiclass_name=multiclass.onnx
multiclass_place=models/selfie_multiclass
licences=(LICENSE THIRD_PARTY.md models/yunet/LICENSE models/face_landmarks_detector/LICENSE
    models/yunet/MODEL_CARD.md models/face_landmarks_detector/MODEL_CARD.md
    models/selfie_segmenter_landscape/LICENSE models/selfie_segmenter_landscape/MODEL_CARD.md
    models/selfie_multiclass/LICENSE models/selfie_multiclass/MODEL_CARD.md
    assets/fonts/pretendard/OFL.txt assets/covers/emoji/LICENSE
    assets/covers/emoji/LICENSE-2.0.txt
    assets/covers/health-mask/LICENSE assets/covers/health-mask/LICENSE-2.0.txt
    assets/icons/LICENSE
    onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt)
# The line about.hbs writes on the licence page, which check-bundle.sh looks
# for (the_page_mark_is_in_about_hbs pins the two together).
page_mark='This page lists the licenses of the projects used in Garim.'
repository_url=https://github.com/ndotcom/garim

# ---- fixture parts --------------------------------------------------------

bin=$tmp/bin
mkdir -p "$bin"
echo 'int main(void) { return 0; }' >"$bin/main.c"
echo 'int fixture_function(void) { return 1; }' >"$bin/lib.c"

# exe <out> <arch> <minimum> [clang arguments...]
exe() {
    local out=$1 arch=$2 minimum=$3
    shift 3
    xcrun clang -arch "$arch" -mmacosx-version-min="$minimum" "$bin/main.c" "$@" -o "$out"
}

# dylib <out> <install name> <minimum> [clang arguments...]
dylib() {
    local out=$1 name=$2 minimum=$3
    shift 3
    xcrun clang -arch arm64 -mmacosx-version-min="$minimum" -dynamiclib \
        -install_name "$name" "$bin/lib.c" "$@" -o "$out"
}

exe "$bin/main" arm64 13.0
exe "$bin/main-12" arm64 12.0
exe "$bin/main-11" arm64 11.0
exe "$bin/main-12.3" arm64 12.3
exe "$bin/main-x86-10.13" x86_64 10.13
exe "$bin/main-x86-15" x86_64 15.0
lipo -create "$bin/main" "$bin/main-x86-10.13" -output "$bin/main-fat-old"
lipo -create "$bin/main" "$bin/main-x86-15" -output "$bin/main-fat-high"
# Universal files that hold one arm64 slice: lipo -archs prints "arm64" for
# them as for a thin file.
lipo "$bin/main" -create -output "$bin/main-fat-one"
lipo "$bin/main" -create -fat64 -output "$bin/main-fat64-one"
exe "$bin/main-swift" arm64 13.0 -L"$(xcrun --show-sdk-path)/usr/lib/swift" -lswiftCore
exe "$bin/main-foreign-rpath" arm64 13.0 -Wl,-rpath,/opt/fixture/lib
xcrun vtool -set-build-version macos 15.0 15.0 -replace -output "$bin/ext-15" "$bin/main" 2>/dev/null

dylib "$bin/runtime" @rpath/libonnxruntime.1.dylib 13.0
dylib "$bin/runtime-14" @rpath/libonnxruntime.1.dylib 14.0
xcrun vtool -remove-build-version macos -output "$bin/runtime-unreadable" "$bin/runtime" 2>/dev/null
dylib "$bin/runtime-x86" @rpath/libonnxruntime.1.dylib 13.0 -arch x86_64
lipo "$bin/runtime" -create -output "$bin/runtime-fat-one"
# A static archive of arm64 objects, which lipo reads as well.
xcrun clang -arch arm64 -mmacosx-version-min=13.0 -c "$bin/lib.c" -o "$bin/lib.o"
xcrun libtool -static "$bin/lib.o" -o "$bin/libfixture.a"
dylib "$bin/libfixture.dylib" /usr/local/lib/libfixture.dylib 13.0
dylib "$bin/libextra.dylib" @rpath/libextra.dylib 13.0
dylib "$bin/runtime-foreign" @rpath/libonnxruntime.1.dylib 13.0 "$bin/libfixture.dylib"
exe "$bin/main-foreign" arm64 13.0 "$bin/libfixture.dylib"
exe "$bin/main-rpath" arm64 13.0 "$bin/libextra.dylib" -Wl,-rpath,@executable_path/../Frameworks

printf 'not a model: a fixture for check-bundle-test.sh\n' >"$bin/$model_name"
model_hash=$(shasum -a 256 "$bin/$model_name" | cut -d' ' -f1)
# Each model's bytes differ from the others', so each hash names one file.
printf 'not a landmark model: a fixture for check-bundle-test.sh\n' >"$bin/$landmark_name"
landmark_hash=$(shasum -a 256 "$bin/$landmark_name" | cut -d' ' -f1)
printf 'not a segmentation model: a fixture for check-bundle-test.sh\n' >"$bin/$segmenter_name"
segmenter_hash=$(shasum -a 256 "$bin/$segmenter_name" | cut -d' ' -f1)
printf 'not a multiclass segmentation model: a fixture for check-bundle-test.sh\n' >"$bin/$multiclass_name"
multiclass_hash=$(shasum -a 256 "$bin/$multiclass_name" | cut -d' ' -f1)

# The commented entry ahead of the real ones must not be read. The landmark
# entry comes first, as in the real manifest.
yunet_entry="[[model]]
name    = \"yunet\"
license = \"MIT\"
file    = \"$model_name\"
sha256  = \"$model_hash\""
landmark_entry="[[model]]
name    = \"face_landmarks_detector\"
license = \"Apache-2.0\"
file    = \"$landmark_name\"
sha256  = \"$landmark_hash\""
segmenter_entry="[[model]]
name    = \"selfie_segmenter_landscape\"
license = \"Apache-2.0\"
file    = \"$segmenter_name\"
sha256  = \"$segmenter_hash\""
multiclass_entry="[[model]]
name    = \"selfie_multiclass\"
license = \"Apache-2.0\"
file    = \"$multiclass_name\"
sha256  = \"$multiclass_hash\""
manifest=$tmp/MANIFEST.toml
cat >"$manifest" <<EOF
# [[model]]
# name     = "yunet"
# file     = "commented.onnx"
# sha256   = "0000000000000000000000000000000000000000000000000000000000000000"

$landmark_entry

$multiclass_entry

$segmenter_entry

$yunet_entry
EOF
# A workspace manifest whose [workspace.package] version is write_plist's
# CFBundleShortVersionString, 0.0.1.
workspace=$tmp/Cargo.toml
printf '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.0.1"\nedition = "2024"\n' >"$workspace"
# The extension's own VERSION file (CameraExtension/VERSION's form), at the
# repository's extension version: sign.sh --host checks with the
# repository's file, so the fixture extension carries that version. It must
# differ from the workspace's 0.0.1, as a real one does.
ext_v=$("$scripts/extension-version.sh" "$scripts/../CameraExtension/VERSION") || {
    echo "FAIL the repository's $scripts/../CameraExtension/VERSION cannot be read; no case is run"
    exit 1
}
[[ $ext_v != 0.0.1 ]] || {
    echo "FAIL the repository's extension version is the fixture workspace version 0.0.1; no case is run"
    exit 1
}
extension_version=$tmp/VERSION
printf 'version = %s\ninputs = %s\nprofile-expires = 2044-08-09\n' "$ext_v" "$(printf 'a%.0s' {1..64})" \
    >"$extension_version"
# Three copies of the manifest, each without one entry: the landmark's,
# the segmenter's or the multiclass segmenter's.
no_landmark_manifest=$tmp/no-landmark-MANIFEST.toml
printf '%s\n\n%s\n\n%s\n' "$multiclass_entry" "$segmenter_entry" "$yunet_entry" >"$no_landmark_manifest"
no_segmenter_manifest=$tmp/no-segmenter-MANIFEST.toml
printf '%s\n\n%s\n\n%s\n' "$landmark_entry" "$multiclass_entry" "$yunet_entry" >"$no_segmenter_manifest"
no_multiclass_manifest=$tmp/no-multiclass-MANIFEST.toml
printf '%s\n\n%s\n\n%s\n' "$landmark_entry" "$segmenter_entry" "$yunet_entry" >"$no_multiclass_manifest"

# write_plist <file> <identifier> <executable> <build number>
write_plist() {
    plutil -create xml1 "$1"
    plutil -insert CFBundleIdentifier -string "$2" "$1"
    plutil -insert CFBundleExecutable -string "$3" "$1"
    plutil -insert CFBundleName -string Garim "$1"
    plutil -insert CFBundlePackageType -string APPL "$1"
    plutil -insert CFBundleShortVersionString -string 0.0.1 "$1"
    plutil -insert CFBundleVersion -string "$4" "$1"
    plutil -insert LSMinimumSystemVersion -string 13.0 "$1"
    plutil -insert LSUIElement -bool YES "$1"
}

# The extension and the runtime directory are also inputs of bundle-host.sh.
extension_src=$tmp/parts/$extension_name.systemextension
mkdir -p "$extension_src/Contents/MacOS"
cp "$bin/main" "$extension_src/Contents/MacOS/$extension_name"
write_plist "$extension_src/Contents/Info.plist" "$extension_name" "$extension_name" 1
# A development bundle's extension: the host's build number and its own version.
plutil -replace CFBundleShortVersionString -string "$ext_v" "$extension_src/Contents/Info.plist"
# The built extension carries CMakeLists.txt's development sentence, which
# bundle-host.sh replaces in the host bundle's copy; read here by lines,
# a carriage return dropped.
extension_literal=$(tr -d '\r' <"$scripts/../CMakeLists.txt" |
    sed -n 's/^set(GARIM_SYSEXT_USAGE_DESCRIPTION "\(.*\)")$/\1/p')
[[ -n $extension_literal ]] || {
    echo "FAIL no GARIM_SYSEXT_USAGE_DESCRIPTION in CMakeLists.txt; no case is run"
    exit 1
}
plutil -insert NSSystemExtensionUsageDescription -string "$extension_literal" "$extension_src/Contents/Info.plist"
host_plist=$tmp/parts/Info.plist
write_plist "$host_plist" me.netwalk.garim Garim 1
# The host's three keys of HostApp/Info.plist.in that the extension does not carry.
plutil -insert LSApplicationCategoryType -string public.app-category.video "$host_plist"
plutil -insert NSHumanReadableCopyright -string 'Fixture copyright line.' "$host_plist"
plutil -insert CFBundleIconFile -string Garim "$host_plist"
# The launch agent's property list is the repository's own file, so the
# good bundle pins it to the rule `agent`.
agent_name=me.netwalk.garim.camera-start.plist
agent_plist=$scripts/../HostApp/$agent_name
[[ -f $agent_plist ]] || {
    echo "FAIL no $agent_plist; no case is run"
    exit 1
}
runtime_dir=$tmp/parts/runtime
mkdir -p "$runtime_dir"
cp "$bin/runtime" "$runtime_dir/libonnxruntime.dylib"
echo 'fixture licence' >"$runtime_dir/LICENSE"
echo 'fixture notices' >"$runtime_dir/ThirdPartyNotices.txt"

good=$tmp/good/Garim.app
mkdir -p "$good/Contents/MacOS" "$good/Contents/Frameworks" \
    "$good/Contents/Resources/models/yunet" "$good/Contents/Resources/$landmark_place" \
    "$good/Contents/Resources/$segmenter_place" "$good/Contents/Resources/$multiclass_place" \
    "$good/Contents/Library/SystemExtensions" "$good/Contents/Library/LaunchAgents"
cp "$host_plist" "$good/Contents/Info.plist"
cp "$agent_plist" "$good/Contents/Library/LaunchAgents/"
cp "$bin/main" "$good/Contents/MacOS/Garim"
cp "$bin/runtime" "$good/Contents/Frameworks/libonnxruntime.dylib"
cp "$bin/$model_name" "$good/Contents/Resources/models/yunet/$model_name"
cp "$bin/$landmark_name" "$good/Contents/Resources/$landmark_place/$landmark_name"
cp "$bin/$segmenter_name" "$good/Contents/Resources/$segmenter_place/$segmenter_name"
cp "$bin/$multiclass_name" "$good/Contents/Resources/$multiclass_place/$multiclass_name"
for f in "${licences[@]}"; do
    mkdir -p "$(dirname "$good/Contents/Resources/licenses/$f")"
    echo "fixture stand-in for $f" >"$good/Contents/Resources/licenses/$f"
done
printf '<html><body><p>%s</p></body></html>\n' "$page_mark" >"$good/Contents/Resources/licenses/THIRD_PARTY_LICENSES.html"
printf '%s v0.0.1\n' "$repository_url" >"$good/Contents/Resources/licenses/SOURCE.txt"
cp -R "$extension_src" "$good/Contents/Library/SystemExtensions/"
# A stand-in for the app icon; the check reads only that it is there and not empty.
echo 'fixture icon' >"$good/Contents/Resources/Garim.icns"
# png_header <width> <height> <bit depth> <colour type>: the 26 bytes of a
# PNG's signature and header, all the rule `not-running` reads; a stand-in
# for the "Garim is not running" picture, made with printf alone.
png_header() {
    printf '\211PNG\r\n\032\n\000\000\000\rIHDR'
    png_bytes "$(($1 >> 24 & 255))" "$(($1 >> 16 & 255))" "$(($1 >> 8 & 255))" "$(($1 & 255))" \
        "$(($2 >> 24 & 255))" "$(($2 >> 16 & 255))" "$(($2 >> 8 & 255))" "$(($2 & 255))" "$3" "$4"
}
# png_bytes <value 0 to 255>...: each value as one byte (`%b` reads \0NNN
# as an octal byte, so the format string stays a constant).
png_bytes() {
    local value
    for value; do printf '%b' "\\0$(printf %03o "$value")"; done
}
picture_place=Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Resources/not-running.png
mkdir -p "$(dirname "$good/$picture_place")"
png_header 1280 720 8 2 >"$good/$picture_place"
# The extension's usage text, as bundle-host.sh sets it, and a fluent
# directory holding it for check-bundle.sh --i18n.
extension_text='Fixture extension text.'
plutil -replace NSSystemExtensionUsageDescription -string "$extension_text" \
    "$good/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist"
i18n=$tmp/i18n
mkdir -p "$i18n/en" "$i18n/ko"
printf '# A fixture.\nextension-usage-description = %s\n' "$extension_text" >"$i18n/en/macos-extension.ftl"
# The languages the fixture bundle carries, by the directories that hold a
# macos.ftl (scripts/languages.sh); the texts are not compared by the check.
printf 'camera-usage-description = Fixture camera text.\n' >"$i18n/en/macos.ftl"
printf 'camera-usage-description = Fixture camera text, Korean.\n' >"$i18n/ko/macos.ftl"
# The camera usage description, written directly (not by usage-string.sh):
# the plist's value equals the English file's.
plutil -insert NSCameraUsageDescription -string 'Fixture camera text.' "$good/Contents/Info.plist"
# write_strings <file> <value>: an InfoPlist.strings holding the usage key.
write_strings() {
    mkdir -p "$(dirname "$1")"
    printf '"NSCameraUsageDescription" = "%s";\n' "$2" >"$1"
}
write_strings "$good/Contents/Resources/en.lproj/InfoPlist.strings" 'Fixture camera text.'
write_strings "$good/Contents/Resources/ko.lproj/InfoPlist.strings" 'Fixture camera text, Korean.'

# ---- the case runner ------------------------------------------------------

# fresh <case>: a copy of the good bundle at $app; $ext is its extension.
fresh() {
    mkdir -p "$tmp/cases/$1"
    cp -R "$good" "$tmp/cases/$1/"
    app=$tmp/cases/$1/Garim.app
    ext=$app/Contents/Library/SystemExtensions/$extension_name.systemextension
    agent=$app/Contents/Library/LaunchAgents/$agent_name
}

# run_check [extra arguments...]: the check on $app with the fixture manifest.
run_check() {
    status=0
    out=$("$check" "$app" --manifest "$manifest" "$@" 2>&1) || status=$?
}

# verdict <case> <status> [text | !text]...: every text must appear in the
# output, every !text must not.
verdict() {
    local name=$1 want=$2 ok=1 p line
    shift 2
    [[ $status -eq $want ]] || ok=0
    for p in "$@"; do
        if [[ $p == '!'* ]]; then
            if grep -qF -- "${p#!}" <<<"$out"; then ok=0; fi
        elif ! grep -qF -- "$p" <<<"$out"; then
            ok=0
        fi
    done
    if ((ok)); then
        echo "ok   $name"
    else
        echo "FAIL $name (status $status, wanted $want)"
        [[ -z $out ]] || while IFS= read -r line; do printf '     | %s\n' "$line"; done <<<"$out"
        failures=$((failures + 1))
    fi
}

# The extension's usage text: never empty; with --i18n, the text of
# <dir>/en/macos-extension.ftl.
extension_place=Contents/Library/SystemExtensions/$extension_name.systemextension
extension_empty="check-bundle: usage: $extension_place's NSSystemExtensionUsageDescription is missing or empty"
extension_unlike="check-bundle: usage: $extension_place's NSSystemExtensionUsageDescription is not the text of i18n/en/macos-extension.ftl"
extension_note="check-bundle: note: usage: the extension's text is not compared with the fluent file (no --i18n)"
last_note='check-bundle: note: licence files: no SOURCE.txt'

# release_form: $app in the form release.sh builds (Config/Version.cmake
# with GARIM_RELEASE ON).
release_form() {
    plutil -replace CFBundleVersion -string 0.0.1 "$app/Contents/Info.plist"
    plutil -replace CFBundleVersion -string "$ext_v" "$ext/Contents/Info.plist"
}

# summary: the last line of each part.
summary() {

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
}
