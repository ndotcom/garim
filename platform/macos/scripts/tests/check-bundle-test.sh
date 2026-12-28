#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for check-bundle.sh (ADR-0019's Confirmation for the host bundle).
#
# Builds a small GOOD Garim.app from synthetic parts: tiny C programs for
# the host, the runtime library and the extension, a fake model whose name
# and SHA-256 go into a fixture manifest in models/MANIFEST.toml's format,
# and one-line licence files. Each case copies the good bundle, breaks one
# thing, runs the check and asserts its exit status and the rule ids in its
# output. Nothing of the product is built or run, nothing is fetched.
#
# usage: scripts/tests/check-bundle-test.sh     (macOS with the command-line tools)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

scripts=$(cd "$(dirname "$0")/.." && pwd)
check=$scripts/check-bundle.sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/check-bundle-test.XXXXXX")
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

# ---- cases: check-bundle.sh -----------------------------------------------

fresh the_good_bundle_passes
run_check
verdict the_good_bundle_passes 0 '!check-bundle: layout:' '!check-bundle: model-once:' '!check-bundle: attributes:'

fresh the_manifest_is_required
status=0
out=$("$check" "$app" 2>&1) || status=$?
verdict the_manifest_is_required 64

fresh a_manifest_hash_that_is_not_hex_is_refused
sed "s/^sha256  = .*/sha256  = \"$(printf 'z%.0s' {1..64})\"/" "$manifest" >"$tmp/bad-manifest.toml"
status=0
out=$("$check" "$app" --manifest "$tmp/bad-manifest.toml" 2>&1) || status=$?
verdict a_manifest_hash_that_is_not_hex_is_refused 1 'check-bundle: model-once:'

fresh a_second_file_in_macos_fails
: >"$app/Contents/MacOS/extra"
run_check
verdict a_second_file_in_macos_fails 1 'check-bundle: layout:'

fresh an_executable_named_otherwise_fails
mv "$app/Contents/MacOS/Garim" "$app/Contents/MacOS/Other"
run_check
verdict an_executable_named_otherwise_fails 1 'check-bundle: layout:'

fresh an_executable_key_named_otherwise_fails
mv "$app/Contents/MacOS/Garim" "$app/Contents/MacOS/Other"
plutil -replace CFBundleExecutable -string Other "$app/Contents/Info.plist"
run_check
verdict an_executable_key_named_otherwise_fails 1 'check-bundle: plist:' '!check-bundle: layout:'

fresh a_missing_runtime_fails
rm "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check
verdict a_missing_runtime_fails 1 'check-bundle: layout:'

fresh a_second_extension_fails
cp -R "$ext" "$app/Contents/Library/SystemExtensions/other.systemextension"
run_check
verdict a_second_extension_fails 1 'check-bundle: layout:'

fresh a_symlink_in_the_bundle_fails
ln -s ../MacOS/Garim "$app/Contents/Resources/link"
run_check
verdict a_symlink_in_the_bundle_fails 1 'check-bundle: layout:'

fresh the_runtime_duplicated_in_macos_fails
cp "$bin/runtime" "$app/Contents/MacOS/libonnxruntime.dylib"
run_check
verdict the_runtime_duplicated_in_macos_fails 1 'check-bundle: runtime-once:' 'check-bundle: layout:'

fresh the_runtime_renamed_in_resources_fails
cp "$bin/runtime" "$app/Contents/Resources/data.bin"
run_check
verdict the_runtime_renamed_in_resources_fails 1 'check-bundle: runtime-once:'

fresh the_runtime_inside_the_extension_fails
mkdir -p "$ext/Contents/Resources"
cp "$bin/runtime" "$ext/Contents/Resources/data.bin"
run_check
verdict the_runtime_inside_the_extension_fails 1 'check-bundle: runtime-once:'

fresh a_second_libonnxruntime_by_name_fails
echo other >"$app/Contents/Resources/libonnxruntime.1.dylib"
run_check
verdict a_second_libonnxruntime_by_name_fails 1 'check-bundle: runtime-once:'

fresh the_model_duplicated_under_another_name_fails
cp "$bin/$model_name" "$app/Contents/Resources/copy.bin"
run_check
verdict the_model_duplicated_under_another_name_fails 1 'check-bundle: model-once:'

fresh the_model_moved_fails
mv "$app/Contents/Resources/models/yunet/$model_name" "$app/Contents/Resources/$model_name"
run_check
verdict the_model_moved_fails 1 'check-bundle: model-once:'

fresh a_missing_model_fails
rm "$app/Contents/Resources/models/yunet/$model_name"
run_check
verdict a_missing_model_fails 1 'check-bundle: model-once:'

fresh a_model_named_otherwise_fails
mv "$app/Contents/Resources/models/yunet/$model_name" "$app/Contents/Resources/models/yunet/other.onnx"
run_check
verdict a_model_named_otherwise_fails 1 'check-bundle: model-once:'

# The second model, the face landmarks: each verdict names its own place
# and never the first model's.
fresh the_landmark_model_at_its_place_passes
run_check
verdict the_landmark_model_at_its_place_passes 0 '!check-bundle: model-once:'

fresh a_missing_landmark_model_fails
rm "$app/Contents/Resources/$landmark_place/$landmark_name"
run_check
verdict a_missing_landmark_model_fails 1 \
    "check-bundle: model-once: no Contents/Resources/$landmark_place/$landmark_name" '!models/yunet'

fresh a_landmark_model_with_a_wrong_hash_fails
printf 'X' | dd of="$app/Contents/Resources/$landmark_place/$landmark_name" bs=1 seek=0 conv=notrunc 2>/dev/null
run_check
verdict a_landmark_model_with_a_wrong_hash_fails 1 \
    "check-bundle: model-once: Contents/Resources/$landmark_place/$landmark_name does not have" '!models/yunet'

fresh a_third_onnx_file_fails
echo third >"$app/Contents/Resources/$landmark_place/third.onnx"
run_check
verdict a_third_onnx_file_fails 1 \
    "check-bundle: model-once: Contents/Resources/$landmark_place/third.onnx: an .onnx file outside" '!models/yunet'

fresh the_landmark_models_bytes_at_a_second_place_fail
cp "$bin/$landmark_name" "$app/Contents/Resources/landmarks.bin"
run_check
verdict the_landmark_models_bytes_at_a_second_place_fail 1 \
    "check-bundle: model-once: Contents/Resources/landmarks.bin has the face_landmarks_detector model's SHA-256" \
    '!models/yunet' '!yunet model'

fresh a_missing_landmark_licence_fails
rm "$app/Contents/Resources/licenses/$landmark_place/LICENSE"
run_check
verdict a_missing_landmark_licence_fails 1 \
    "check-bundle: licences: Contents/Resources/licenses/$landmark_place/LICENSE is missing" '!models/yunet'

fresh a_manifest_without_the_landmark_entry_fails
status=0
out=$("$check" "$app" --manifest "$no_landmark_manifest" 2>&1) || status=$?
verdict a_manifest_without_the_landmark_entry_fails 1 \
    "check-bundle: model-once: the manifest's face_landmarks_detector entry has no usable file and sha256" \
    '!yunet entry' '!selfie_segmenter_landscape entry' '!selfie_multiclass entry' '!models/yunet'

# An unusable entry of one model does not stop the check of the next one.
fresh a_manifest_without_the_yunet_entry_still_checks_the_landmark_model
printf '[[model]]\nname    = "face_landmarks_detector"\nfile    = "%s"\nsha256  = "%s"\n' \
    "$landmark_name" "$landmark_hash" >"$tmp/landmark-only-MANIFEST.toml"
printf 'X' | dd of="$app/Contents/Resources/$landmark_place/$landmark_name" bs=1 seek=0 conv=notrunc 2>/dev/null
status=0
out=$("$check" "$app" --manifest "$tmp/landmark-only-MANIFEST.toml" 2>&1) || status=$?
verdict a_manifest_without_the_yunet_entry_still_checks_the_landmark_model 1 \
    "the manifest's yunet entry has no usable file and sha256" \
    "the manifest's selfie_segmenter_landscape entry has no usable file and sha256" \
    "the manifest's selfie_multiclass entry has no usable file and sha256" \
    "Contents/Resources/$landmark_place/$landmark_name does not have"

# The third model, the person segmentation: each verdict names its own
# place and never the other models'.
fresh a_missing_segmenter_model_fails
rm "$app/Contents/Resources/$segmenter_place/$segmenter_name"
run_check
verdict a_missing_segmenter_model_fails 1 \
    "check-bundle: model-once: no Contents/Resources/$segmenter_place/$segmenter_name" \
    '!models/yunet' '!face_landmarks_detector/'

fresh a_segmenter_model_with_another_hash_fails
printf 'X' | dd of="$app/Contents/Resources/$segmenter_place/$segmenter_name" bs=1 seek=0 conv=notrunc 2>/dev/null
run_check
verdict a_segmenter_model_with_another_hash_fails 1 \
    "check-bundle: model-once: Contents/Resources/$segmenter_place/$segmenter_name does not have the manifest's SHA-256" \
    '!models/yunet' '!face_landmarks_detector/'

fresh a_manifest_without_the_segmenter_entry_fails
status=0
out=$("$check" "$app" --manifest "$no_segmenter_manifest" 2>&1) || status=$?
verdict a_manifest_without_the_segmenter_entry_fails 1 \
    "check-bundle: model-once: the manifest's selfie_segmenter_landscape entry has no usable file and sha256" \
    '!yunet entry' '!face_landmarks_detector entry' '!selfie_multiclass entry' '!models/yunet' \
    '!face_landmarks_detector/'

fresh a_missing_segmenter_licence_fails
rm "$app/Contents/Resources/licenses/$segmenter_place/LICENSE"
run_check
verdict a_missing_segmenter_licence_fails 1 \
    "check-bundle: licences: Contents/Resources/licenses/$segmenter_place/LICENSE is missing" \
    '!models/yunet' '!face_landmarks_detector/'

# The fourth model, the multiclass person segmentation: each verdict names
# its own place or entry and never the other models'.
fresh a_bundle_without_the_multiclass_model_fails
rm "$app/Contents/Resources/$multiclass_place/$multiclass_name"
run_check
verdict a_bundle_without_the_multiclass_model_fails 1 \
    'check-bundle: model-once: no Contents/Resources/models/selfie_multiclass/multiclass.onnx' \
    '!models/yunet' '!face_landmarks_detector/' '!selfie_segmenter_landscape/'

fresh a_manifest_without_the_multiclass_entry_fails
status=0
out=$("$check" "$app" --manifest "$no_multiclass_manifest" 2>&1) || status=$?
verdict a_manifest_without_the_multiclass_entry_fails 1 \
    "check-bundle: model-once: the manifest's selfie_multiclass entry has no usable file and sha256" \
    '!yunet entry' '!face_landmarks_detector entry' '!selfie_segmenter_landscape entry'

fresh a_missing_multiclass_licence_fails
rm "$app/Contents/Resources/licenses/$multiclass_place/LICENSE"
run_check
verdict a_missing_multiclass_licence_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/models/selfie_multiclass/LICENSE is missing' \
    '!models/yunet' '!face_landmarks_detector/' '!selfie_segmenter_landscape/'

fresh a_wrong_identifier_fails
plutil -replace CFBundleIdentifier -string me.netwalk.other "$app/Contents/Info.plist"
run_check
verdict a_wrong_identifier_fails 1 'check-bundle: plist:'

fresh an_unexpanded_placeholder_fails
# shellcheck disable=SC2016 # the literal placeholder is the test's input
plutil -replace CFBundleName -string '$(PRODUCT_NAME)' "$app/Contents/Info.plist"
run_check
verdict an_unexpanded_placeholder_fails 1 'check-bundle: plist:'

fresh an_unexpanded_placeholder_in_the_extension_fails
plutil -insert CMIOExtension -dictionary "$ext/Contents/Info.plist"
# shellcheck disable=SC2016 # the literal placeholder is the test's input
plutil -insert CMIOExtension.CMIOExtensionMachServiceName -string '$(TeamIdentifierPrefix)x' "$ext/Contents/Info.plist"
run_check
verdict an_unexpanded_placeholder_in_the_extension_fails 1 'check-bundle: plist:'

fresh mismatched_build_numbers_fail
plutil -replace CFBundleVersion -string 2 "$ext/Contents/Info.plist"
run_check
verdict mismatched_build_numbers_fail 1 'check-bundle: plist:'

# The camera usage description: the one key, in the plist and in en.lproj
# and ko.lproj, the plist's value the English one.
fresh a_missing_usage_key_fails
plutil -remove NSCameraUsageDescription "$app/Contents/Info.plist"
run_check
verdict a_missing_usage_key_fails 1 'check-bundle: usage:'

fresh a_second_usage_key_fails
plutil -insert NSMicrophoneUsageDescription -string x "$app/Contents/Info.plist"
run_check
verdict a_second_usage_key_fails 1 'check-bundle: usage:'

fresh an_empty_usage_value_fails
plutil -replace NSCameraUsageDescription -string '' "$app/Contents/Info.plist"
run_check
verdict an_empty_usage_value_fails 1 'check-bundle: usage:'

fresh the_usage_key_without_localizations_fails
rm -r "$app/Contents/Resources/en.lproj" "$app/Contents/Resources/ko.lproj"
run_check
verdict the_usage_key_without_localizations_fails 1 'check-bundle: usage:'

# With --i18n the localisations are exactly the languages of the i18n
# directory (scripts/languages.sh); en.lproj is required with or without it.
fresh a_missing_korean_localization_fails
rm -r "$app/Contents/Resources/ko.lproj"
run_check --i18n "$i18n"
verdict a_missing_korean_localization_fails 1 \
    'check-bundle: usage: Contents/Resources lacks ko.lproj, which i18n/ko calls for'

fresh an_extra_localization_fails
cp -R "$app/Contents/Resources/en.lproj" "$app/Contents/Resources/qaa.lproj"
run_check --i18n "$i18n"
verdict an_extra_localization_fails 1 \
    'check-bundle: usage: Contents/Resources/qaa.lproj is a folder no directory of i18n names'

# A newline in a folder's name is no separator between names, and the
# message stays on one line, the name escaped.
fresh a_localization_named_with_a_newline_fails_usage
write_strings "$app/Contents/Resources/ko"$'\n'"en.lproj/InfoPlist.strings" 'Fixture camera text, Korean.'
run_check --i18n "$i18n"
! grep -q '^en\.lproj' <<<"$out" || status=999
verdict a_localization_named_with_a_newline_fails_usage 1 \
    "check-bundle: usage: \$'Contents/Resources/ko\\nen.lproj' is a folder no directory of i18n names"

# A folder spelt in another letter case is not en.lproj (a two-step rename,
# for a case-insensitive volume).
fresh a_localization_spelt_in_another_case_fails
mv "$app/Contents/Resources/en.lproj" "$app/Contents/Resources/en-renamed"
mv "$app/Contents/Resources/en-renamed" "$app/Contents/Resources/en.LPROJ"
run_check --i18n "$i18n"
verdict a_localization_spelt_in_another_case_fails 1 \
    'check-bundle: usage: Contents/Resources lacks en.lproj, which i18n/en calls for' \
    'check-bundle: usage: Contents/Resources must hold en.lproj'

fresh a_third_language_with_its_localization_passes
cp -R "$i18n" "$tmp/third-i18n"
mkdir "$tmp/third-i18n/qaa"
printf 'camera-usage-description = A third language.\n' >"$tmp/third-i18n/qaa/macos.ftl"
write_strings "$app/Contents/Resources/qaa.lproj/InfoPlist.strings" 'A third language.'
run_check --i18n "$tmp/third-i18n"
verdict a_third_language_with_its_localization_passes 0 '!check-bundle: usage:'

fresh without_i18n_the_localizations_are_not_compared
rm -r "$app/Contents/Resources/ko.lproj"
run_check
verdict without_i18n_the_localizations_are_not_compared 0 '!check-bundle: usage:' \
    'check-bundle: note: usage: the localisations are not compared with the i18n directories (no --i18n)'

fresh a_bundle_without_english_fails
rm -r "$app/Contents/Resources/en.lproj"
run_check
verdict a_bundle_without_english_fails 1 'check-bundle: usage: Contents/Resources must hold en.lproj'

# Every localisation is held to the one form, not only en and ko.
fresh an_extra_localization_is_still_held_to_the_form
write_strings "$app/Contents/Resources/qaa.lproj/InfoPlist.strings" 'A third language.'
echo 'fixture' >"$app/Contents/Resources/qaa.lproj/InfoPlist.stringsdict"
run_check
verdict an_extra_localization_is_still_held_to_the_form 1 \
    'check-bundle: usage: Contents/Resources/qaa.lproj must hold only InfoPlist.strings; it holds 2 entries'

fresh a_strings_file_that_does_not_lint_fails
echo '"NSCameraUsageDescription" = "unterminated' >"$app/Contents/Resources/ko.lproj/InfoPlist.strings"
run_check
verdict a_strings_file_that_does_not_lint_fails 1 'check-bundle: usage:'

fresh a_second_key_in_a_strings_file_fails
echo '"CFBundleName" = "x";' >>"$app/Contents/Resources/ko.lproj/InfoPlist.strings"
run_check
verdict a_second_key_in_a_strings_file_fails 1 'check-bundle: usage:'

# plutil keeps only the last of a repeated key, so the line is counted.
fresh the_key_twice_in_a_strings_file_fails
echo '"NSCameraUsageDescription" = "Fixture camera text.";' >>"$app/Contents/Resources/en.lproj/InfoPlist.strings"
run_check
verdict the_key_twice_in_a_strings_file_fails 1 'is not the one line bundle-host.sh writes'

# The check accepts only the one line bundle-host.sh writes.
fresh an_unquoted_second_key_in_a_strings_file_fails
# The same text as the plist's, so only the one-line rule can fail it.
echo 'NSCameraUsageDescription = "Fixture camera text.";' >>"$app/Contents/Resources/en.lproj/InfoPlist.strings"
run_check
verdict an_unquoted_second_key_in_a_strings_file_fails 1 'is not the one line bundle-host.sh writes' '!differs from'

fresh a_value_over_two_lines_in_a_strings_file_fails
printf '"NSCameraUsageDescription" = "Fixture camera\ntext, Korean.";\n' >"$app/Contents/Resources/ko.lproj/InfoPlist.strings"
run_check
verdict a_value_over_two_lines_in_a_strings_file_fails 1 'is not the one line bundle-host.sh writes'

fresh a_comment_line_in_a_strings_file_fails
printf '/* a comment */\n"NSCameraUsageDescription" = "Fixture camera text, Korean.";\n' \
    >"$app/Contents/Resources/ko.lproj/InfoPlist.strings"
run_check
verdict a_comment_line_in_a_strings_file_fails 1 'is not the one line bundle-host.sh writes'

fresh a_strings_file_without_its_newline_fails
printf '"NSCameraUsageDescription" = "Fixture camera text, Korean.";' >"$app/Contents/Resources/ko.lproj/InfoPlist.strings"
run_check
verdict a_strings_file_without_its_newline_fails 1 'is not the one line bundle-host.sh writes'

# Nothing else that macOS could read the plist's text from.
fresh an_extra_file_in_a_localization_fails
echo 'fixture' >"$app/Contents/Resources/en.lproj/InfoPlist.stringsdict"
run_check
verdict an_extra_file_in_a_localization_fails 1 'en.lproj must hold only InfoPlist.strings'

fresh an_info_plist_table_in_resources_fails
echo 'fixture' >"$app/Contents/Resources/InfoPlist.loctable"
run_check
verdict an_info_plist_table_in_resources_fails 1 'Contents/Resources holds no InfoPlist.* beside the .lproj directories'

fresh an_empty_value_in_a_strings_file_fails
write_strings "$app/Contents/Resources/ko.lproj/InfoPlist.strings" ''
run_check
verdict an_empty_value_in_a_strings_file_fails 1 'check-bundle: usage:'

fresh a_plist_value_that_differs_from_english_fails
plutil -replace NSCameraUsageDescription -string 'Other text.' "$app/Contents/Info.plist"
run_check
verdict a_plist_value_that_differs_from_english_fails 1 'check-bundle: usage:'

# The extension's usage text: never empty; with --i18n, the text of
# <dir>/en/macos-extension.ftl.
extension_place=Contents/Library/SystemExtensions/$extension_name.systemextension
extension_empty="check-bundle: usage: $extension_place's NSSystemExtensionUsageDescription is missing or empty"
extension_unlike="check-bundle: usage: $extension_place's NSSystemExtensionUsageDescription is not the text of i18n/en/macos-extension.ftl"
extension_note="check-bundle: note: usage: the extension's text is not compared with the fluent file (no --i18n)"
last_note='check-bundle: note: licence files: no SOURCE.txt'

fresh the_good_bundle_passes_with_i18n
run_check --i18n "$i18n"
verdict "the_good_bundle_passes (with --i18n)" 0 '!check-bundle: usage:' "!$extension_note"

fresh an_extension_with_an_empty_usage_text_fails
plutil -replace NSSystemExtensionUsageDescription -string '' "$ext/Contents/Info.plist"
run_check
verdict "an_extension_with_an_empty_usage_text_fails (empty)" 1 "$extension_empty"
plutil -remove NSSystemExtensionUsageDescription "$ext/Contents/Info.plist"
run_check
verdict "an_extension_with_an_empty_usage_text_fails (missing)" 1 "$extension_empty"

fresh an_extension_usage_text_unlike_the_fluent_text_fails
plutil -replace NSSystemExtensionUsageDescription -string "$extension_literal" "$ext/Contents/Info.plist"
run_check --i18n "$i18n"
verdict an_extension_usage_text_unlike_the_fluent_text_fails 1 "$extension_unlike"

fresh the_extension_usage_text_is_compared_only_with_i18n
plutil -replace NSSystemExtensionUsageDescription -string "$extension_literal" "$ext/Contents/Info.plist"
run_check
verdict the_extension_usage_text_is_compared_only_with_i18n 0 "$extension_note" '!check-bundle: usage:'

# A relative directory is taken from where the check is started.
fresh an_i18n_option_given_relative_is_read_from_the_working_directory
status=0
out=$(cd "$tmp" && "$check" "$app" --manifest "$manifest" --i18n i18n 2>&1) || status=$?
verdict an_i18n_option_given_relative_is_read_from_the_working_directory 0 '!check-bundle: usage:' \
    "!$extension_note"
plutil -replace NSSystemExtensionUsageDescription -string "$extension_literal" "$ext/Contents/Info.plist"
status=0
out=$(cd "$tmp" && "$check" "$app" --manifest "$manifest" --i18n i18n 2>&1) || status=$?
verdict "an_i18n_option_given_relative_is_read_from_the_working_directory (unlike)" 1 "$extension_unlike"

for place in "$i18n/en/macos-extension.ftl" "$tmp/no-such-i18n"; do
    fresh "an_i18n_option_that_is_not_a_directory_is_bad_usage_$(basename "$place")"
    run_check --i18n "$place"
    verdict "an_i18n_option_that_is_not_a_directory_is_bad_usage ($(basename "$place"))" 64 '!check-bundle: '
done
fresh an_i18n_option_without_a_value_is_bad_usage
run_check --i18n
verdict an_i18n_option_without_a_value_is_bad_usage 64 '!check-bundle: '

fresh a_fluent_file_the_reader_refuses_fails_usage_and_the_rest_runs
rm "$app/Contents/Resources/licenses/SOURCE.txt"
mkdir -p "$tmp/refused-i18n/en"
# shellcheck disable=SC2016 # the literal placeable is the test's input
printf 'extension-usage-description = A { $name }\n' >"$tmp/refused-i18n/en/macos-extension.ftl"
run_check --i18n "$tmp/refused-i18n"
verdict a_fluent_file_the_reader_refuses_fails_usage_and_the_rest_runs 1 \
    "check-bundle: usage: usage-string.sh: $tmp/refused-i18n/en/macos-extension.ftl: the text holds { or }" \
    "check-bundle: usage: languages.sh: $tmp/refused-i18n/en/macos.ftl: missing or not a regular file" \
    '!check-bundle: usage: check-bundle' "!$extension_unlike" '!lacks' '!a folder no directory of i18n names' \
    "$last_note"

fresh an_i18n_directory_without_the_extension_file_fails_usage
rm "$app/Contents/Resources/licenses/SOURCE.txt"
mkdir -p "$tmp/empty-i18n"
run_check --i18n "$tmp/empty-i18n"
verdict an_i18n_directory_without_the_extension_file_fails_usage 1 \
    "check-bundle: usage: usage-string.sh: $tmp/empty-i18n/en/macos-extension.ftl: cannot be read" \
    "check-bundle: usage: languages.sh: $tmp/empty-i18n: no en" '!lacks' '!a folder no directory of i18n names' \
    "$last_note"

fresh a_bundle_without_an_extension_fails_and_the_rest_runs
rm "$app/Contents/Resources/licenses/SOURCE.txt"
rm -r "$ext"
run_check --i18n "$i18n"
verdict a_bundle_without_an_extension_fails_and_the_rest_runs 1 'check-bundle: layout:' "$last_note"

fresh a_minimum_that_is_not_a_version_fails
plutil -replace LSMinimumSystemVersion -string 13 "$app/Contents/Info.plist"
run_check
verdict a_minimum_that_is_not_a_version_fails 1 'check-bundle: plist:'

fresh an_x86_64_slice_fails
cp "$bin/main-fat-old" "$app/Contents/MacOS/Garim"
run_check
verdict an_x86_64_slice_fails 1 'check-bundle: arch:'

fresh an_x86_64_slice_in_the_runtime_fails
cp "$bin/runtime-x86" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check
verdict an_x86_64_slice_in_the_runtime_fails 1 'check-bundle: arch:'

# A universal file with one arm64 slice: lipo calls it "arm64", only its
# first bytes tell it from a thin file.
thin_magic='does not begin with the thin 64-bit Mach-O magic'

fresh a_universal_host_executable_with_one_arm64_slice_fails
cp "$bin/main-fat-one" "$app/Contents/MacOS/Garim"
run_check
verdict a_universal_host_executable_with_one_arm64_slice_fails 1 \
    "$thin_magic" '!not arm64 only' '!check-bundle: layout:'

fresh a_universal_64_host_executable_with_one_arm64_slice_fails
cp "$bin/main-fat64-one" "$app/Contents/MacOS/Garim"
run_check
verdict a_universal_64_host_executable_with_one_arm64_slice_fails 1 \
    "$thin_magic" '!not arm64 only' '!check-bundle: layout:'

fresh a_universal_runtime_with_one_arm64_slice_fails
cp "$bin/runtime-fat-one" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check
verdict a_universal_runtime_with_one_arm64_slice_fails 1 \
    "$thin_magic" '!not arm64 only' '!check-bundle: layout:'

fresh a_universal_extension_executable_with_one_arm64_slice_fails
cp "$bin/main-fat-one" "$ext/Contents/MacOS/$extension_name"
run_check
verdict a_universal_extension_executable_with_one_arm64_slice_fails 1 \
    "$thin_magic" '!not arm64 only' '!check-bundle: layout:'

fresh an_arm64_static_archive_fails_arch
cp "$bin/libfixture.a" "$app/Contents/Resources/fixture"
run_check
verdict an_arm64_static_archive_fails_arch 1 \
    "$thin_magic" '!not arm64 only' '!check-bundle: layout:' '!check-bundle: minimum'

fresh a_higher_minimum_fails
cp "$bin/runtime-14" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check
verdict a_higher_minimum_fails 1 'check-bundle: minimum:'

fresh a_higher_minimum_in_the_extension_fails
cp "$bin/ext-15" "$ext/Contents/MacOS/$extension_name"
run_check
verdict a_higher_minimum_in_the_extension_fails 1 'check-bundle: minimum:'

fresh minimum_report_mode_prints_and_passes
cp "$bin/runtime-14" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check --minimum report
verdict minimum_report_mode_prints_and_passes 0 'check-bundle: minimum (reported):' '!check-bundle: minimum:'

# The x86_64 slice carries LC_VERSION_MIN_MACOSX 10.13: it must be read,
# not called unreadable, and it is below the plist's.
fresh minimum_report_mode_still_fails_other_rules
cp "$bin/main-fat-old" "$app/Contents/MacOS/Garim"
run_check --minimum report
verdict minimum_report_mode_still_fails_other_rules 1 'check-bundle: arch:' \
    '!check-bundle: minimum-unreadable:' '!check-bundle: minimum (reported):'

fresh an_unreadable_minimum_fails_in_report_mode
cp "$bin/runtime-unreadable" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check --minimum report
verdict an_unreadable_minimum_fails_in_report_mode 1 'check-bundle: minimum-unreadable:'

fresh a_fat_file_is_read_slice_by_slice
cp "$bin/main-fat-high" "$app/Contents/MacOS/Garim"
run_check
verdict a_fat_file_is_read_slice_by_slice 1 'check-bundle: minimum:'

fresh a_lower_minimum_in_the_host_is_a_note_not_a_failure
cp "$bin/main-12" "$app/Contents/MacOS/Garim"
run_check
verdict a_lower_minimum_in_the_host_is_a_note_not_a_failure 0 'check-bundle: note: minimum'

# A pin of the layout the build produces, not a test of a rule (it passes
# on the check as it stands): the plist declares 14.0 for the runtime
# library, the host is built for rustc's default, the extension for the
# Swift deployment target 12.3. The default mode passes, with a note for
# each slice below the plist.
fresh a_bundle_declaring_14_with_older_slices_passes
plutil -replace LSMinimumSystemVersion -string 14.0 "$app/Contents/Info.plist"
cp "$bin/runtime-14" "$app/Contents/Frameworks/libonnxruntime.dylib"
cp "$bin/main-11" "$app/Contents/MacOS/Garim"
cp "$bin/main-12.3" "$ext/Contents/MacOS/$extension_name"
run_check
verdict a_bundle_declaring_14_with_older_slices_passes 0 \
    'is built for macOS 11.0, the plist says 14.0' 'is built for macOS 12.3, the plist says 14.0' \
    '!check-bundle: minimum:' '!check-bundle: minimum (reported):'

fresh a_non_system_dependency_fails
cp "$bin/main-foreign" "$app/Contents/MacOS/Garim"
run_check
verdict a_non_system_dependency_fails 1 'check-bundle: dependencies:'

fresh a_non_system_dependency_of_the_runtime_fails
cp "$bin/runtime-foreign" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_check
verdict a_non_system_dependency_of_the_runtime_fails 1 'check-bundle: dependencies:'

fresh its_own_install_name_is_not_a_dependency
run_check
verdict its_own_install_name_is_not_a_dependency 0 '!check-bundle: dependencies:'

fresh an_rpath_dependency_the_bundle_lacks_fails
cp "$bin/main-rpath" "$app/Contents/MacOS/Garim"
run_check
verdict an_rpath_dependency_the_bundle_lacks_fails 1 'check-bundle: dependencies:'

fresh an_rpath_dependency_the_bundle_holds_passes
cp "$bin/main-rpath" "$app/Contents/MacOS/Garim"
cp "$bin/libextra.dylib" "$app/Contents/Frameworks/libextra.dylib"
run_check
verdict an_rpath_dependency_the_bundle_holds_passes 0

fresh a_foreign_rpath_fails
cp "$bin/main-foreign-rpath" "$app/Contents/MacOS/Garim"
run_check
verdict a_foreign_rpath_fails 1 'check-bundle: dependencies:'

fresh a_swift_linked_main_executable_fails
cp "$bin/main-swift" "$app/Contents/MacOS/Garim"
run_check
verdict a_swift_linked_main_executable_fails 1 'check-bundle: not-the-tool:' '!check-bundle: dependencies:'

fresh a_missing_licence_file_fails
rm "$app/Contents/Resources/licenses/onnxruntime/ThirdPartyNotices.txt"
run_check
verdict a_missing_licence_file_fails 1 'check-bundle: licences:'

fresh a_licence_file_that_is_empty_fails
: >"$app/Contents/Resources/licenses/onnxruntime/ThirdPartyNotices.txt"
run_check
verdict a_licence_file_that_is_empty_fails 1 'check-bundle: licences:' 'empty'

fresh a_model_with_one_byte_changed_at_its_place_fails
printf 'X' | dd of="$app/Contents/Resources/models/yunet/$model_name" bs=1 seek=0 conv=notrunc 2>/dev/null
run_check
verdict a_model_with_one_byte_changed_at_its_place_fails 1 'check-bundle: model-once:'

# File names: every file is seen whatever its name.
fresh a_runtime_copy_with_a_backslash_in_its_name_fails
cp "$bin/runtime" "$app/Contents/Resources/copy\\name"
run_check
verdict a_runtime_copy_with_a_backslash_in_its_name_fails 1 'check-bundle: layout:'

fresh a_model_copy_with_a_newline_in_its_name_fails
cp "$bin/$model_name" "$app/Contents/Resources/model"$'\n'"copy"
run_check
verdict a_model_copy_with_a_newline_in_its_name_fails 1 'check-bundle: layout:'

fresh a_foreign_slice_in_a_file_ending_in_a_space_fails
cp "$bin/main-fat-old" "$app/Contents/Resources/tool "
run_check
verdict a_foreign_slice_in_a_file_ending_in_a_space_fails 1 'check-bundle: layout:'

# The fixed places hold real binaries.
fresh an_executable_that_is_a_directory_fails
rm "$app/Contents/MacOS/Garim"
mkdir "$app/Contents/MacOS/Garim"
run_check
verdict an_executable_that_is_a_directory_fails 1 'check-bundle: layout:'

fresh an_executable_that_is_a_text_file_fails
echo text >"$app/Contents/MacOS/Garim"
run_check
verdict an_executable_that_is_a_text_file_fails 1 'check-bundle: layout:'

fresh an_extension_without_its_executable_fails
rm "$ext/Contents/MacOS/$extension_name"
run_check
verdict an_extension_without_its_executable_fails 1 'check-bundle: layout:'

fresh an_extension_inside_the_extension_fails
mkdir -p "$ext/Contents/Library/SystemExtensions"
cp -R "$extension_src" "$ext/Contents/Library/SystemExtensions/"
run_check
verdict an_extension_inside_the_extension_fails 1 'check-bundle: layout:'

fresh an_extension_with_another_identifier_fails
plutil -replace CFBundleIdentifier -string me.netwalk.other "$ext/Contents/Info.plist"
run_check
verdict an_extension_with_another_identifier_fails 1 'check-bundle: layout:'

# The launch agent (ADR-0012 item 2): one property list of exactly the
# agent's keys.
events='LaunchEvents.com\.apple\.notifyd\.matching'

fresh a_missing_agent_fails
rm "$agent"
run_check
verdict a_missing_agent_fails 1 "check-bundle: agent: Contents/Library/LaunchAgents must hold exactly $agent_name"

fresh a_second_agent_fails
cp "$agent" "$app/Contents/Library/LaunchAgents/other.plist"
run_check
verdict a_second_agent_fails 1 "check-bundle: agent: Contents/Library/LaunchAgents must hold exactly $agent_name"

fresh a_third_directory_in_library_fails
mkdir "$app/Contents/Library/LoginItems"
run_check
verdict a_third_directory_in_library_fails 1 \
    'check-bundle: agent: Contents/Library must hold exactly SystemExtensions and LaunchAgents'

fresh an_agent_that_does_not_parse_fails
echo 'not a property list' >"$agent"
run_check
verdict an_agent_that_does_not_parse_fails 1 "check-bundle: agent: Contents/Library/LaunchAgents/$agent_name does not pass plutil -lint"

fresh an_agent_with_another_program_fails
plutil -replace BundleProgram -string Contents/MacOS/Other "$agent"
run_check
verdict an_agent_with_another_program_fails 1 'check-bundle: agent: its BundleProgram is not Contents/MacOS/Garim'

fresh an_agent_with_another_argument_fails
plutil -replace ProgramArguments.1 -string --other "$agent"
run_check
verdict an_agent_with_another_argument_fails 1 'check-bundle: agent: its ProgramArguments is not Garim --started-by-camera'

fresh an_agent_with_another_label_fails
plutil -replace Label -string me.netwalk.other "$agent"
run_check
verdict an_agent_with_another_label_fails 1 'check-bundle: agent: its Label is not me.netwalk.garim.camera-start'

fresh an_agent_kept_alive_fails
plutil -insert KeepAlive -bool YES "$agent"
run_check
verdict an_agent_kept_alive_fails 1 'check-bundle: agent: it holds the key KeepAlive, which the agent does not have'

fresh an_agent_with_an_unknown_key_fails
plutil -insert ThrottleInterval -integer 10 "$agent"
run_check
verdict an_agent_with_an_unknown_key_fails 1 'check-bundle: agent: it holds the key ThrottleInterval, which the agent does not have'

fresh an_agent_without_its_session_limit_fails
plutil -remove LimitLoadToSessionType "$agent"
run_check
verdict an_agent_without_its_session_limit_fails 1 'check-bundle: agent: it lacks the key LimitLoadToSessionType'

fresh an_agent_run_at_load_fails
plutil -replace RunAtLoad -bool YES "$agent"
run_check
verdict an_agent_run_at_load_fails 1 'check-bundle: agent: its RunAtLoad is not false'

fresh an_agent_of_another_process_type_fails
plutil -replace ProcessType -string Background "$agent"
run_check
verdict an_agent_of_another_process_type_fails 1 'check-bundle: agent: its ProcessType is not Interactive'

fresh an_agent_waiting_for_another_notification_fails
plutil -replace "$events.camera-reader-started.Notification" -string me.netwalk.other "$agent"
run_check
verdict an_agent_waiting_for_another_notification_fails 1 \
    'check-bundle: agent: its LaunchEvents is not the one notification me.netwalk.garim.camera-reader-started'

fresh an_agent_with_a_second_launch_event_fails
plutil -insert "$events.second" -dictionary "$agent"
plutil -insert "$events.second.Notification" -string me.netwalk.other "$agent"
run_check
verdict an_agent_with_a_second_launch_event_fails 1 \
    'check-bundle: agent: its LaunchEvents is not the one notification me.netwalk.garim.camera-reader-started'

fresh a_linked_agent_fails
mv "$agent" "$app/Contents/Library/agent-target.plist"
ln -s ../agent-target.plist "$agent"
run_check
verdict a_linked_agent_fails 1 "check-bundle: agent: Contents/Library/LaunchAgents must hold exactly $agent_name, a regular file"

fresh a_hidden_second_agent_fails
cp "$agent" "$app/Contents/Library/LaunchAgents/.x.plist"
run_check
verdict a_hidden_second_agent_fails 1 "check-bundle: agent: Contents/Library/LaunchAgents must hold exactly $agent_name"

fresh an_agent_run_at_load_as_a_string_fails
plutil -replace RunAtLoad -string false "$agent"
run_check
verdict an_agent_run_at_load_as_a_string_fails 1 'check-bundle: agent: its RunAtLoad is not false'

fresh an_agent_event_with_a_second_key_fails
plutil -insert "$events.camera-reader-started.Other" -string me.netwalk.other "$agent"
run_check
verdict an_agent_event_with_a_second_key_fails 1 \
    'check-bundle: agent: its LaunchEvents is not the one notification me.netwalk.garim.camera-reader-started'

# One directory whose name holds both names and a space: the listing is
# compared name by name, not as one string.
fresh a_library_entry_with_both_names_fails
mv "$app/Contents/Library/SystemExtensions" "$app/Contents/Library/LaunchAgents SystemExtensions"
run_check
verdict a_library_entry_with_both_names_fails 1 \
    'check-bundle: agent: Contents/Library must hold exactly SystemExtensions and LaunchAgents'

# launchd reads a binary property list as well as an XML one.
fresh a_binary_agent_passes
plutil -convert binary1 "$agent"
run_check
verdict a_binary_agent_passes 0 '!check-bundle: agent:'

fresh the_agents_program_follows_the_executable_key
mv "$app/Contents/MacOS/Garim" "$app/Contents/MacOS/Other"
plutil -replace CFBundleExecutable -string Other "$app/Contents/Info.plist"
run_check
verdict the_agents_program_follows_the_executable_key 1 'check-bundle: agent: its BundleProgram is not Contents/MacOS/Other'

# Dependencies stay in the system or the bundle.
fresh a_dependency_that_climbs_out_of_usr_lib_fails
cp "$bin/main" "$app/Contents/MacOS/Garim"
xcrun install_name_tool -change /usr/lib/libSystem.B.dylib /usr/lib/../../opt/x/liby.dylib \
    "$app/Contents/MacOS/Garim" 2>/dev/null
run_check
verdict a_dependency_that_climbs_out_of_usr_lib_fails 1 'check-bundle: dependencies:'

fresh a_run_path_leaving_the_bundle_fails
exe "$app/Contents/MacOS/Garim" arm64 13.0 -Wl,-rpath,@executable_path/../../../../opt/x
run_check
verdict a_run_path_leaving_the_bundle_fails 1 'check-bundle: dependencies:'

fresh a_run_path_beside_usr_lib_fails
exe "$app/Contents/MacOS/Garim" arm64 13.0 -Wl,-rpath,/usr/libevil
run_check
verdict a_run_path_beside_usr_lib_fails 1 'check-bundle: dependencies:'

fresh an_rpath_dependency_held_outside_frameworks_fails
cp "$bin/main-rpath" "$app/Contents/MacOS/Garim"
cp "$bin/libextra.dylib" "$app/Contents/Resources/libextra.dylib"
run_check
verdict an_rpath_dependency_held_outside_frameworks_fails 1 'check-bundle: dependencies:'

fresh a_weak_non_system_dependency_fails
exe "$app/Contents/MacOS/Garim" arm64 13.0 -Wl,-weak_library,"$bin/libfixture.dylib"
run_check
verdict a_weak_non_system_dependency_fails 1 'check-bundle: dependencies:'

# Nowhere else (ADR-0019).
fresh a_second_library_in_frameworks_fails
cp "$bin/libextra.dylib" "$app/Contents/Frameworks/libextra.dylib"
run_check
verdict a_second_library_in_frameworks_fails 1 'check-bundle: layout:'

fresh another_onnx_file_fails
echo other >"$app/Contents/Resources/other.onnx"
run_check
verdict another_onnx_file_fails 1 'check-bundle: model-once:'

fresh a_dylib_outside_frameworks_fails
cp "$bin/libextra.dylib" "$app/Contents/Resources/data"
run_check
verdict a_dylib_outside_frameworks_fails 1 'check-bundle: layout:'

# Versions.
fresh a_minimum_with_a_leading_zero_is_refused
plutil -replace LSMinimumSystemVersion -string 013.0 "$app/Contents/Info.plist"
run_check
verdict a_minimum_with_a_leading_zero_is_refused 1 'check-bundle: plist:'

fresh a_missing_build_number_fails
plutil -remove CFBundleVersion "$app/Contents/Info.plist"
plutil -remove CFBundleVersion "$ext/Contents/Info.plist"
run_check
verdict a_missing_build_number_fails 1 'check-bundle: plist:'

# Every rule runs, even when a file cannot be read; the last rule's note
# shows that the script reached its end.
fresh an_unreadable_file_is_a_violation_and_the_rest_runs
rm "$app/Contents/Resources/licenses/SOURCE.txt"
chmod 000 "$app/Contents/Resources/licenses/LICENSE"
run_check
chmod 644 "$app/Contents/Resources/licenses/LICENSE"
verdict an_unreadable_file_is_a_violation_and_the_rest_runs 1 'check-bundle: layout:' \
    'check-bundle: note: licence files: no SOURCE.txt'

fresh an_unparseable_extension_plist_is_a_violation_and_the_rest_runs
rm "$app/Contents/Resources/licenses/SOURCE.txt"
echo 'not a plist' >"$ext/Contents/Info.plist"
run_check
verdict an_unparseable_extension_plist_is_a_violation_and_the_rest_runs 1 'check-bundle: plist:' \
    'check-bundle: note: licence files: no SOURCE.txt'

fresh a_manifest_with_crlf_is_read
sed $'s/$/\r/' "$manifest" >"$tmp/crlf-manifest.toml"
status=0
out=$("$check" "$app" --manifest "$tmp/crlf-manifest.toml" 2>&1) || status=$?
verdict a_manifest_with_crlf_is_read 0 '!check-bundle: model-once:'

# Run paths are tied to a place: @executable_path/../Frameworks only in the
# host executable, @loader_path anywhere, /usr/lib below that.
fresh a_run_path_climbing_four_levels_from_the_host_fails
exe "$app/Contents/MacOS/Garim" arm64 13.0 -Wl,-rpath,@loader_path/../../../../Frameworks
run_check
verdict a_run_path_climbing_four_levels_from_the_host_fails 1 'check-bundle: dependencies:'

fresh the_hosts_frameworks_run_path_in_another_file_fails
dylib "$app/Contents/Frameworks/libonnxruntime.dylib" @rpath/libonnxruntime.1.dylib 13.0 \
    -Wl,-rpath,@executable_path/../Frameworks
run_check
verdict the_hosts_frameworks_run_path_in_another_file_fails 1 'check-bundle: dependencies:'

# The extension would look for an @rpath library in its own Frameworks.
fresh an_rpath_dependency_of_the_extension_fails
exe "$ext/Contents/MacOS/$extension_name" arm64 13.0 "$bin/libextra.dylib"
cp "$bin/libextra.dylib" "$app/Contents/Frameworks/libextra.dylib"
run_check
verdict an_rpath_dependency_of_the_extension_fails 1 'check-bundle: dependencies:'

fresh a_file_beside_contents_fails
: >"$app/README"
run_check
verdict a_file_beside_contents_fails 1 'check-bundle: layout:'

# A directory the check cannot read or search hides what it holds.
for mode in 000 444; do
    fresh "a_directory_that_cannot_be_searched_is_a_violation_$mode"
    mkdir "$app/Contents/Resources/hidden"
    cp "$bin/runtime" "$app/Contents/Resources/hidden/data"
    chmod "$mode" "$app/Contents/Resources/hidden"
    run_check
    chmod 755 "$app/Contents/Resources/hidden"
    verdict "a_directory_that_cannot_be_searched_is_a_violation ($mode)" 1 'check-bundle: layout:'
done

# The file system ignores case, so the names are compared without it.
fresh another_onnx_file_in_capitals_fails
echo other >"$app/Contents/Resources/OTHER.ONNX"
run_check
verdict another_onnx_file_in_capitals_fails 1 'check-bundle: model-once:'

fresh a_runtime_named_in_capitals_fails
echo other >"$app/Contents/Resources/LIBONNXRUNTIME.txt"
run_check
verdict a_runtime_named_in_capitals_fails 1 'check-bundle: runtime-once:'

fresh a_loadable_bundle_outside_frameworks_fails
xcrun clang -arch arm64 -mmacosx-version-min=13.0 -bundle "$bin/lib.c" -o "$app/Contents/Resources/plugin"
run_check
verdict a_loadable_bundle_outside_frameworks_fails 1 'check-bundle: layout:'

fresh several_trailing_slashes_are_handled
status=0
out=$("$check" "$app//" --manifest "$manifest" 2>&1) || status=$?
verdict several_trailing_slashes_are_handled 0 '!check-bundle: layout:'

# ---- cases: check-bundle.sh, the versions ---------------------------------

# set_build_number <build number>: CFBundleVersion of both plists of $app.
set_build_number() {
    plutil -replace CFBundleVersion -string "$1" "$app/Contents/Info.plist"
    plutil -replace CFBundleVersion -string "$1" "$ext/Contents/Info.plist"
}

# Pins: the 7 variant here, and every variant of the next loop, gave the
# same result under the digits-only rule this one replaced.
for number in 7 7.1 7.1.2; do
    fresh "cfbundleversion_of_one_two_or_three_integers_passes_$number"
    set_build_number "$number"
    run_check
    verdict "cfbundleversion_of_one_two_or_three_integers_passes ($number)" 0 '!check-bundle: plist:'
done

for number in 1.2.3.4 1a ''; do
    fresh "cfbundleversion_of_four_parts_letters_or_empty_fails_${number:-empty}"
    set_build_number "$number"
    run_check
    verdict "cfbundleversion_of_four_parts_letters_or_empty_fails ('$number')" 1 \
        'check-bundle: plist: CFBundleVersion'
done

fresh the_workspace_version_matching_both_plists_passes
run_check --workspace-manifest "$workspace" --extension-version "$extension_version"
verdict the_workspace_version_matching_both_plists_passes 0 '!check-bundle: version:' '!check-bundle: note: version:'

fresh a_host_short_version_other_than_the_workspace_fails
plutil -replace CFBundleShortVersionString -string 0.0.2 "$app/Contents/Info.plist"
run_check --workspace-manifest "$workspace"
verdict a_host_short_version_other_than_the_workspace_fails 1 \
    "check-bundle: version: Contents/Info.plist's CFBundleShortVersionString '0.0.2' is not the workspace version 0.0.1" \
    '!systemextension/Contents/Info.plist'

fresh an_extension_short_version_other_than_its_own_version_fails
plutil -replace CFBundleShortVersionString -string 0.0.2 "$ext/Contents/Info.plist"
run_check --workspace-manifest "$workspace" --extension-version "$extension_version"
verdict an_extension_short_version_other_than_its_own_version_fails 1 \
    "check-bundle: version: Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist's CFBundleShortVersionString '0.0.2' is not the extension's version $ext_v" \
    "!version: Contents/Info.plist's"

fresh an_unusable_workspace_version_fails_the_version_rule
printf '[workspace.package]\nversion = "0.0.1-beta"\n' >"$tmp/unusable-Cargo.toml"
run_check --workspace-manifest "$tmp/unusable-Cargo.toml"
verdict an_unusable_workspace_version_fails_the_version_rule 1 \
    'check-bundle: version: workspace-version: ' "got '0.0.1-beta'"

fresh without_a_workspace_manifest_the_version_is_noted_not_failed
plutil -replace CFBundleShortVersionString -string 9.9.9 "$app/Contents/Info.plist"
# SOURCE.txt names the tag of the plist's version.
printf '%s v9.9.9\n' "$repository_url" >"$app/Contents/Resources/licenses/SOURCE.txt"
run_check
verdict without_a_workspace_manifest_the_version_is_noted_not_failed 0 \
    'check-bundle: note: version: not compared with the workspace' '!check-bundle: version:'

# Pins: an unknown option already exited 64 before these options existed.
# They still pin the new refusals: without the -f check a manifest that is
# not a file fails the version rule (exit 1); without the release refusal
# --release alone passes with a note (exit 0), and with --minimum report it
# fails on the fixture's CFBundleVersion 1 (exit 1).
for place in "$tmp/absent-Cargo.toml" "$tmp"; do
    fresh "a_workspace_manifest_that_is_not_a_file_is_bad_usage_$(basename "$place")"
    run_check --workspace-manifest "$place"
    verdict "a_workspace_manifest_that_is_not_a_file_is_bad_usage ($(basename "$place"))" 64 '!check-bundle: '
done

fresh a_workspace_manifest_option_without_a_value_is_bad_usage
run_check --workspace-manifest
verdict a_workspace_manifest_option_without_a_value_is_bad_usage 64 '!check-bundle: '

fresh release_without_a_workspace_manifest_is_bad_usage
run_check --release --extension-version "$extension_version"
verdict release_without_a_workspace_manifest_is_bad_usage 64 '!check-bundle: '

fresh release_with_minimum_report_is_bad_usage
run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version" --minimum report
verdict release_with_minimum_report_is_bad_usage 64 '!check-bundle: '

# check-bundle.sh finds workspace-version.sh beside itself; a copy of the
# check alone must fail the rule, never pass it silently.
fresh a_missing_workspace_version_script_fails_the_version_rule
mkdir "$tmp/lone-check"
cp "$check" "$tmp/lone-check/check-bundle.sh"
status=0
out=$("$tmp/lone-check/check-bundle.sh" "$app" --manifest "$manifest" --workspace-manifest "$workspace" 2>&1) || status=$?
verdict a_missing_workspace_version_script_fails_the_version_rule 1 'check-bundle: version: ' \
    'workspace-version.sh'

# A release bundle's CFBundleVersion is the version string itself: the
# workspace's for the host, the extension's own for the extension.
# release_form: $app in the form release.sh builds (Config/Version.cmake
# with GARIM_RELEASE ON).
release_form() {
    plutil -replace CFBundleVersion -string 0.0.1 "$app/Contents/Info.plist"
    plutil -replace CFBundleVersion -string "$ext_v" "$ext/Contents/Info.plist"
}
fresh a_release_needs_cfbundleversion_to_be_the_version
run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version"
verdict "a_release_needs_cfbundleversion_to_be_the_version (1 fails)" 1 \
    "check-bundle: version: Contents/Info.plist's CFBundleVersion is not the workspace version 0.0.1 (a release bundle)" \
    "check-bundle: version: Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist's CFBundleVersion is not the extension's version $ext_v (a release bundle)"
release_form
run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version"
verdict "a_release_needs_cfbundleversion_to_be_the_version (0.0.1 passes)" 0 '!check-bundle: version:'

# ---- cases: check-bundle.sh, the extension's own version -------------------

ext_rel=Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist
fresh a_release_bundle_whose_extension_carries_its_own_version_passes
release_form
run_check --workspace-manifest "$workspace" --extension-version "$extension_version" --release
verdict "a_release_bundle_whose_extension_carries_its_own_version_passes (--release)" 0 \
    '!check-bundle: plist:' '!check-bundle: version:' '!check-bundle: note: plist:' '!check-bundle: note: version:'
run_check --workspace-manifest "$workspace" --extension-version "$extension_version"
verdict "a_release_bundle_whose_extension_carries_its_own_version_passes (without --release)" 0 \
    '!check-bundle: plist:' '!check-bundle: version:' '!check-bundle: note: plist:' '!check-bundle: note: version:'

fresh a_release_bundle_whose_extension_carries_the_hosts_version_fails
release_form
plutil -replace CFBundleVersion -string 0.0.1 "$ext/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string 0.0.1 "$ext/Contents/Info.plist"
run_check --workspace-manifest "$workspace" --extension-version "$extension_version"
verdict a_release_bundle_whose_extension_carries_the_hosts_version_fails 1 \
    "check-bundle: plist: $ext_rel's CFBundleVersion is not the extension's version $ext_v" \
    "check-bundle: version: $ext_rel's CFBundleShortVersionString '0.0.1' is not the extension's version $ext_v"

fresh release_without_an_extension_version_is_bad_usage
release_form
run_check --workspace-manifest "$workspace" --release
verdict release_without_an_extension_version_is_bad_usage 64 '!check-bundle: '

fresh a_development_bundle_whose_extension_carries_the_build_number_passes
run_check --workspace-manifest "$workspace" --extension-version "$extension_version"
verdict a_development_bundle_whose_extension_carries_the_build_number_passes 0 \
    '!check-bundle: plist:' '!check-bundle: version:' '!check-bundle: note: plist:' '!check-bundle: note: version:'

fresh a_development_bundle_whose_extension_carries_its_version_as_build_number_fails
plutil -replace CFBundleVersion -string "$ext_v" "$ext/Contents/Info.plist"
run_check --workspace-manifest "$workspace" --extension-version "$extension_version"
verdict a_development_bundle_whose_extension_carries_its_version_as_build_number_fails 1 \
    "check-bundle: plist: $ext_rel's CFBundleVersion differs from the host's (1)"

fresh without_the_option_the_extension_version_is_noted_not_compared
release_form
plutil -replace CFBundleVersion -string 9.9.9 "$ext/Contents/Info.plist"
plutil -replace CFBundleShortVersionString -string 9.9.9 "$ext/Contents/Info.plist"
run_check --workspace-manifest "$workspace"
verdict without_the_option_the_extension_version_is_noted_not_compared 0 \
    "check-bundle: note: plist: the extension's CFBundleVersion is not compared in a release bundle (no --extension-version)" \
    "check-bundle: note: version: the extension's CFBundleShortVersionString is not compared (no --extension-version)" \
    '!check-bundle: plist:' '!check-bundle: version:'

# The extension's CFBundleVersion is a build number in every form, also
# when nothing compares it with a version.
for bad in '' 1.x 1.2.3.4 missing; do
    fresh "a_release_bundle_without_the_option_and_a_bad_extension_build_number_fails_${bad:-empty}"
    release_form
    if [[ $bad == missing ]]; then
        plutil -remove CFBundleVersion "$ext/Contents/Info.plist"
        shown=''
    else
        plutil -replace CFBundleVersion -string "$bad" "$ext/Contents/Info.plist"
        shown=$bad
    fi
    run_check --workspace-manifest "$workspace"
    verdict "a_release_bundle_without_the_option_and_a_bad_extension_build_number_fails (${bad:-empty})" 1 \
        "check-bundle: plist: $ext_rel's CFBundleVersion '$shown' is not one to three integers separated by periods"
done

for place in "$tmp/absent-VERSION" "$tmp"; do
    fresh "an_extension_version_that_is_not_a_file_is_bad_usage_$(basename "$place")"
    run_check --extension-version "$place"
    verdict "an_extension_version_that_is_not_a_file_is_bad_usage ($(basename "$place"))" 64 '!check-bundle: '
done
fresh an_extension_version_option_without_a_value_is_bad_usage
run_check --extension-version
verdict an_extension_version_option_without_a_value_is_bad_usage 64 '!check-bundle: '

fresh an_unusable_extension_version_file_fails_the_version_rule
printf 'version = %s\n' "$ext_v" >"$tmp/unusable-VERSION"
run_check --extension-version "$tmp/unusable-VERSION"
verdict an_unusable_extension_version_file_fails_the_version_rule 1 \
    'check-bundle: version: extension-version: ' 'unusable-VERSION'

# ---- cases: check-bundle.sh, the developer team (ADR-0029) ----------------

# A made-up team; no output may hold it.
fixture_team=ABCDE12345
team_missing='check-bundle: developer-team: Contents/Info.plist has no GarimDeveloperTeam'
team_malformed="check-bundle: developer-team: Contents/Info.plist's GarimDeveloperTeam is not one string of ten characters A-Z and 0-9"

fresh the_developer_team_is_demanded_and_missing_fails
run_check --developer-team required
verdict the_developer_team_is_demanded_and_missing_fails 1 "$team_missing"

fresh the_developer_team_is_demanded_and_well_formed_passes
plutil -insert GarimDeveloperTeam -string "$fixture_team" "$app/Contents/Info.plist"
run_check --developer-team required
verdict the_developer_team_is_demanded_and_well_formed_passes 0 '!check-bundle: developer-team:' "!$fixture_team"

# team_form <case> <plutil type and value...>: a fresh copy whose host plist
# holds the key in that form.
team_form() {
    fresh "$1"
    plutil -insert GarimDeveloperTeam "${@:2}" "$app/Contents/Info.plist"
}
for form in 'an_integer -integer 5' 'an_empty_string -string ""' 'lower_case -string abcde12345' \
    'eleven_characters -string ABCDE123456' "a_string_with_a_trailing_newline -string \$'ABCDE12345\\n'" \
    'a_string_with_a_leading_space -string " ABCDE1234"' 'an_array -array' 'a_dict -dictionary' \
    'data -data QUJDREUxMjM0NQ=='; do
    eval "team_form a_developer_team_that_is_$form"
    run_check --developer-team required
    verdict "a_developer_team_that_is_${form%% *}_fails" 1 "$team_malformed" "!$team_missing" "!$fixture_team"
done
# The trailing newline is in the fixture: plutil prints the string over two lines.
[[ $(plutil -extract GarimDeveloperTeam raw -o - \
    "$tmp/cases/a_developer_team_that_is_a_string_with_a_trailing_newline/Garim.app/Contents/Info.plist") == ABCDE12345 &&
    $(plutil -extract GarimDeveloperTeam xml1 -o - \
        "$tmp/cases/a_developer_team_that_is_a_string_with_a_trailing_newline/Garim.app/Contents/Info.plist" | wc -l | tr -d ' ') == 6 ]] ||
    { echo "FAIL the trailing-newline fixture does not hold a value over two lines"; failures=$((failures + 1)); }

fresh no_developer_team_passes_when_not_demanded
run_check
verdict no_developer_team_passes_when_not_demanded 0 '!check-bundle: developer-team:'

team_form a_malformed_developer_team_fails_even_when_not_demanded -string abcde12345
run_check
verdict a_malformed_developer_team_fails_even_when_not_demanded 1 "$team_malformed"

fresh the_developer_team_option_takes_only_required
run_check --developer-team optional
verdict "the_developer_team_option_takes_only_required (another value)" 64 '!check-bundle: '
run_check --developer-team
verdict "the_developer_team_option_takes_only_required (no value)" 64 '!check-bundle: '

# ---- cases: check-bundle.sh, extended attributes --------------------------

# A file written on this Mac carries com.apple.provenance, which passes
# (the_good_bundle_passes); a downloaded file's two marks fail, named.
fresh a_file_with_a_quarantine_attribute_fails
xattr -w com.apple.quarantine '0081;00000000;Safari;' "$app/Contents/Resources/Garim.icns"
run_check
verdict a_file_with_a_quarantine_attribute_fails 1 \
    'check-bundle: attributes: Contents/Resources/Garim.icns carries com.apple.quarantine' '!0081;'

fresh a_file_with_a_where_froms_attribute_fails
xattr -w com.apple.metadata:kMDItemWhereFroms fixture "$app/Contents/Info.plist"
run_check
verdict a_file_with_a_where_froms_attribute_fails 1 \
    'check-bundle: attributes: Contents/Info.plist carries com.apple.metadata:kMDItemWhereFroms' '!fixture'

fresh another_attribute_passes
xattr -w com.example.x fixture "$app/Contents/Resources/Garim.icns"
run_check
verdict another_attribute_passes 0 '!check-bundle: attributes:'

fresh a_quarantined_bundle_directory_fails
xattr -w com.apple.quarantine '0081;00000000;Safari;' "$app"
run_check
verdict a_quarantined_bundle_directory_fails 1 'check-bundle: attributes: . carries com.apple.quarantine'

fresh an_unreadable_file_makes_the_attributes_unreadable
chmod 000 "$app/Contents/Resources/Garim.icns"
run_check
chmod 644 "$app/Contents/Resources/Garim.icns"
verdict an_unreadable_file_makes_the_attributes_unreadable 1 \
    "check-bundle: attributes: the bundle's extended attributes could not be read"

# ---- cases: check-bundle.sh, the licence page and the source line ---------

# release_copy <case>: a fresh copy whose CFBundleVersion is the version, so
# that only what a case breaks fails a release check.
release_copy() {
    fresh "$1"
    release_form
}
licenses_of() { echo "$app/Contents/Resources/licenses"; }

release_copy a_release_check_requires_the_licence_page
run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version"
verdict "a_release_check_requires_the_licence_page (present passes)" 0 '!check-bundle: licences:' \
    '!check-bundle: note: licence files'
rm "$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version"
verdict a_release_check_requires_the_licence_page 1 \
    'check-bundle: licences: Contents/Resources/licenses/THIRD_PARTY_LICENSES.html is missing (a release bundle carries it)'

fresh outside_a_release_the_page_may_be_absent
rm "$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check
verdict outside_a_release_the_page_may_be_absent 0 '!check-bundle: licences:' \
    'check-bundle: note: licence files: no THIRD_PARTY_LICENSES.html (not a release check)'

fresh an_empty_licence_page_fails
: >"$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check
verdict an_empty_licence_page_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/THIRD_PARTY_LICENSES.html is empty'

fresh a_page_not_made_from_about_hbs_fails
echo '<html><body>another page</body></html>' >"$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check
verdict a_page_not_made_from_about_hbs_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/THIRD_PARTY_LICENSES.html is not made from about.hbs'

fresh a_page_that_is_the_unrendered_template_fails
cp "$(cd "$scripts/../../.." && pwd)/about.hbs" "$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check
verdict a_page_that_is_the_unrendered_template_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/THIRD_PARTY_LICENSES.html holds {{ (a template not rendered)'

# A licence text may hold braces of its own; only the template's directive
# marks a page that was not rendered.
fresh a_page_with_braces_in_a_licence_text_passes
printf '<html><body><p>%s</p><pre>{{ project }}</pre></body></html>\n' "$page_mark" \
    >"$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check
verdict a_page_with_braces_in_a_licence_text_passes 0 '!check-bundle: licences:'

fresh a_truncated_page_fails
printf '<html><body><p>%s</p>\n' "$page_mark" >"$(licenses_of)/THIRD_PARTY_LICENSES.html"
run_check
verdict a_truncated_page_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/THIRD_PARTY_LICENSES.html has no </html> (cut short)'

# constant_of <file> <NAME>: the value of the line NAME='...' or NAME=...
# in <file>, read by lines without their carriage return.
constant_of() {
    local line
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if [[ $line =~ ^$2=\'([^\']+)\'$ || $line =~ ^$2=([^\' ]+)$ ]]; then
            printf '%s' "${BASH_REMATCH[1]}"
            return
        fi
    done <"$1"
}
# The check's PAGE_MARK is what the repository's about.hbs writes; read from
# LF and from CRLF copies of both files (a Windows checkout). The pairs are
# two arrays indexed together, so no path is split at a space.
the_repository=$(cd "$scripts/../../.." && pwd)
sed $'s/$/\r/' "$check" >"$tmp/check-bundle-crlf.sh"
sed $'s/$/\r/' "$the_repository/about.hbs" >"$tmp/about-crlf.hbs"
sources=("$check" "$tmp/check-bundle-crlf.sh")
templates=("$the_repository/about.hbs" "$tmp/about-crlf.hbs")
status=0
out=""
for i in 0 1; do
    mark=$(constant_of "${sources[i]}" PAGE_MARK)
    [[ $mark == "$page_mark" ]] || { status=999; out+="PAGE_MARK of ${sources[i]} is '$mark'"$'\n'; }
    grep -qF -- "$mark" "${templates[i]}" || { status=999; out+="'$mark' is not in ${templates[i]}"$'\n'; }
done
verdict the_page_mark_is_in_about_hbs 0

# listed_licences_of <checker source>: the entries of its LICENCES list, one
# per line: the lines between the line `LICENCES=(` and the next line `)`,
# read by lines without their carriage return and their indentation. The list
# must stay one literal block: a later `LICENCES+=` for assets would not be
# seen by this reader (the loop that adds the models' files is not part of it).
listed_licences_of() {
    local line inside=0
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if ((inside)); then
            [[ $line != ')' ]] || return 0
            printf '%s\n' "${line#"${line%%[![:space:]]*}"}"
        fi
        [[ $line != 'LICENCES=(' ]] || inside=1
    done <"$1"
}
# unlisted_of <listing>: the paths of the listing that the LICENCES list of
# the check (LF or its CRLF copy) does not name, one per line.
unlisted_of() {
    local f source listed
    while IFS= read -r f; do
        for source in "${sources[@]}"; do
            # Read whole first: with pipefail, grep -q closing the pipe early
            # would fail the writer.
            listed=$(listed_licences_of "$source")
            if ! grep -qxF -- "$f" <<<"$listed"; then
                printf '%s\n' "$f"
                break
            fi
        done
    done <<<"$1"
}
# Every licence file the copier delivers under assets/ is one the check
# requires. The copier runs from the repository into $tmp; a second root made
# from its own output plus a made-up assets/icons/NOTICE must then be refused
# by the same check, so a check that names nothing cannot pass.
status=0
mkdir -p "$tmp/packaged"
out=$(cd "$the_repository" && bash scripts/package_asset_licences.sh "$tmp/packaged" 2>&1) || status=999
listing=$(cd "$tmp/packaged" && find assets -type f) || status=999
[[ -n $listing ]] || { status=999; out+=$'\n'"the copier delivered nothing under assets/"; }
while IFS= read -r f; do
    [[ -z $f ]] || out+=$'\n'"$f is packaged but not in LICENCES"
    [[ -z $f ]] || status=999
done <<<"$(unlisted_of "$listing")"
cp -R "$tmp/packaged" "$tmp/fake-root"
mkdir -p "$tmp/fake-root/assets/icons"
: >"$tmp/fake-root/assets/icons/NOTICE"
extra=$(cd "$tmp/fake-root" && bash "$the_repository/scripts/package_asset_licences.sh" "$tmp/packaged-extra" 2>&1) ||
    { status=999; out+=$'\n'"$extra"; }
listing=$(cd "$tmp/packaged-extra" && find assets -type f) || status=999
missing=$(unlisted_of "$listing")
[[ $missing == assets/icons/NOTICE ]] ||
    { status=999; out+=$'\n'"the negative did not fire: unlisted '$missing', wanted assets/icons/NOTICE"; }
verdict every_packaged_asset_licence_is_checked 0

# workspace_repository_of <Cargo.toml>: the value of a `repository = "..."`
# line in its [workspace.package] table, read by lines without their
# carriage return; empty when the table has none.
workspace_repository_of() {
    local line inside=0
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if [[ $line =~ ^[[:space:]]*\[ ]]; then
            ((inside == 0)) || return 0
            [[ ! $line =~ ^[[:space:]]*\[[[:space:]]*workspace\.package[[:space:]]*\] ]] || inside=1
        elif ((inside)) && [[ $line =~ ^[[:space:]]*repository[[:space:]]*=[[:space:]]*\"([^\"]*)\" ]]; then
            printf '%s' "${BASH_REMATCH[1]}"
            return 0
        fi
    done <"$1"
}
# The check's REPOSITORY_URL is the workspace's `repository` when the root
# Cargo.toml names one (read from LF and CRLF copies). Without that key the
# case passes and says so in its name.
sed $'s/$/\r/' "$the_repository/Cargo.toml" >"$tmp/Cargo-crlf.toml"
constant=$(constant_of "$check" REPOSITORY_URL)
status=0
out=""
[[ $constant == "$repository_url" ]] || { status=999; out+="REPOSITORY_URL of $check is '$constant'"$'\n'; }
named=""
for manifest_copy in "$the_repository/Cargo.toml" "$tmp/Cargo-crlf.toml"; do
    named=$(workspace_repository_of "$manifest_copy")
    [[ -z $named || $named == "$constant" ]] ||
        { status=999; out+="$manifest_copy names repository '$named', the check '$constant'"$'\n'; }
done
if [[ -n $named ]]; then
    verdict the_repository_url_is_the_workspaces_when_it_names_one 0
else
    verdict "the_repository_url_is_the_workspaces_when_it_names_one (Cargo.toml names none)" 0
fi

# names_the_icon <plist template>: whether a line <key>CFBundleIconFile</key>
# is followed by a line <string>Garim</string>, read by lines without their
# carriage return and the indentation.
names_the_icon() {
    local line key=0
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        line=${line#"${line%%[![:space:]]*}"}
        if ((key)); then
            [[ $line == '<string>Garim</string>' ]] && return 0
            key=0
        fi
        [[ $line != '<key>CFBundleIconFile</key>' ]] || key=1
    done <"$1"
    return 1
}
# The fixture writes its own plist, so the real template is read here (LF and
# CRLF), and a copy without the key must be refused.
host_template=$the_repository/platform/macos/HostApp/Info.plist.in
sed $'s/$/\r/' "$host_template" >"$tmp/Info-crlf.plist.in"
grep -v CFBundleIconFile "$host_template" >"$tmp/Info-without-icon.plist.in"
status=0
out=""
for template in "$host_template" "$tmp/Info-crlf.plist.in"; do
    names_the_icon "$template" || { status=999; out+="$template does not name the icon Garim"$'\n'; }
done
! names_the_icon "$tmp/Info-without-icon.plist.in" || { status=999; out+="a template without the key passed"$'\n'; }
verdict the_plist_template_names_the_icon 0

fresh a_missing_health_mask_licence_fails
rm "$(licenses_of)/assets/covers/health-mask/LICENSE"
run_check
verdict a_missing_health_mask_licence_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/assets/covers/health-mask/LICENSE is missing'

fresh a_missing_health_mask_apache_text_fails
rm "$(licenses_of)/assets/covers/health-mask/LICENSE-2.0.txt"
run_check
verdict a_missing_health_mask_apache_text_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/assets/covers/health-mask/LICENSE-2.0.txt is missing'

fresh a_missing_icons_licence_fails
rm "$(licenses_of)/assets/icons/LICENSE"
run_check
licence_lines=$(grep -c '^check-bundle: licences:' <<<"$out" || true)
[[ $licence_lines -eq 1 ]] || { status=999; out+=$'\n'"$licence_lines lines begin check-bundle: licences:, wanted 1"; }
verdict a_missing_icons_licence_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/assets/icons/LICENSE is missing'

for model in yunet face_landmarks_detector selfie_segmenter_landscape selfie_multiclass; do
    fresh "a_missing_model_card_fails_$model"
    rm "$(licenses_of)/models/$model/MODEL_CARD.md"
    run_check
    verdict "a_missing_model_card_fails ($model)" 1 \
        "check-bundle: licences: Contents/Resources/licenses/models/$model/MODEL_CARD.md is missing"
done

# A model's NOTICE is required in the bundle when the directory beside the
# manifest holds <model>/NOTICE. The tree holds the fixture manifest and,
# per case, one written NOTICE, removed again by its path when the cases
# that need it are done. Its name holds a space, so a check that splits the
# manifest's path fails these cases.
notice_tree="$tmp/notice tree"
mkdir -p "$notice_tree"
cp "$manifest" "$notice_tree/MANIFEST.toml"
# run_notice_check: the check on $app with the tree's manifest.
run_notice_check() {
    status=0
    out=$("$check" "$app" --manifest "$notice_tree/MANIFEST.toml" 2>&1) || status=$?
}
notice_models=(yunet face_landmarks_detector selfie_segmenter_landscape selfie_multiclass)
for model in "${notice_models[@]}"; do
    mkdir -p "$notice_tree/$model"
    echo "fixture notice of $model" >"$notice_tree/$model/NOTICE"
    fresh "a_model_notice_in_the_tree_missing_from_the_bundle_fails_$model"
    run_notice_check
    others=()
    for other in "${notice_models[@]}"; do
        [[ $other == "$model" ]] || others+=("!models/$other/NOTICE")
    done
    verdict "a_model_notice_in_the_tree_missing_from_the_bundle_fails ($model)" 1 \
        "check-bundle: licences: Contents/Resources/licenses/models/$model/NOTICE is missing" "${others[@]}"
    rm "$notice_tree/$model/NOTICE"
done

echo 'fixture notice of yunet' >"$notice_tree/yunet/NOTICE"
fresh an_empty_model_notice_in_the_bundle_fails
: >"$(licenses_of)/models/yunet/NOTICE"
run_notice_check
verdict an_empty_model_notice_in_the_bundle_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/models/yunet/NOTICE is empty'

fresh a_model_notice_that_is_a_directory_in_the_bundle_fails
mkdir "$(licenses_of)/models/yunet/NOTICE"
run_notice_check
verdict a_model_notice_that_is_a_directory_in_the_bundle_fails 1 \
    'check-bundle: licences: Contents/Resources/licenses/models/yunet/NOTICE is missing'

fresh a_model_notice_in_the_tree_and_the_bundle_passes
echo 'fixture notice of yunet' >"$(licenses_of)/models/yunet/NOTICE"
run_notice_check
verdict a_model_notice_in_the_tree_and_the_bundle_passes 0 '!check-bundle: licences:'

# A manifest named without a directory is read from the working directory,
# and the NOTICE beside it is still required.
fresh a_bare_manifest_name_reads_the_notice_beside_it
status=0
out=$(cd "$notice_tree" && "$check" "$app" --manifest MANIFEST.toml 2>&1) || status=$?
verdict a_bare_manifest_name_reads_the_notice_beside_it 1 \
    'check-bundle: licences: Contents/Resources/licenses/models/yunet/NOTICE is missing'
rm "$notice_tree/yunet/NOTICE"

# A NOTICE in the tree that is not a regular file is not one to ship.
mkdir "$notice_tree/yunet/NOTICE"
fresh a_notice_directory_in_the_tree_requires_nothing
run_notice_check
verdict a_notice_directory_in_the_tree_requires_nothing 0 '!NOTICE'
rmdir "$notice_tree/yunet/NOTICE"

fresh a_missing_copyright_fails
plutil -remove NSHumanReadableCopyright "$app/Contents/Info.plist"
run_check
verdict "a_missing_copyright_fails (missing)" 1 'check-bundle: plist: NSHumanReadableCopyright is missing or empty'
plutil -insert NSHumanReadableCopyright -string '' "$app/Contents/Info.plist"
run_check
verdict "a_missing_copyright_fails (empty)" 1 'check-bundle: plist: NSHumanReadableCopyright is missing or empty'

fresh a_category_other_than_video_fails
plutil -replace LSApplicationCategoryType -string public.app-category.utilities "$app/Contents/Info.plist"
run_check
verdict a_category_other_than_video_fails 1 \
    'check-bundle: plist: LSApplicationCategoryType is not public.app-category.video'

fresh a_missing_icon_fails
rm "$app/Contents/Resources/Garim.icns"
run_check
verdict "a_missing_icon_fails (absent)" 1 'check-bundle: layout: Contents/Resources/Garim.icns is missing or empty'
: >"$app/Contents/Resources/Garim.icns"
run_check
verdict "a_missing_icon_fails (empty)" 1 'check-bundle: layout: Contents/Resources/Garim.icns is missing or empty'

fresh an_icon_key_other_than_garim_fails
plutil -replace CFBundleIconFile -string Garim.icns "$app/Contents/Info.plist"
run_check
verdict "an_icon_key_other_than_garim_fails (another value)" 1 'check-bundle: plist: CFBundleIconFile is not Garim'
plutil -remove CFBundleIconFile "$app/Contents/Info.plist"
run_check
verdict "an_icon_key_other_than_garim_fails (missing)" 1 'check-bundle: plist: CFBundleIconFile is not Garim'

# A pin: stapling a bundle writes its ticket to Contents/CodeResources, and
# no layout rule may refuse that file.
fresh a_stapled_ticket_at_contents_coderesources_passes
printf 'fixture ticket\n' >"$app/Contents/CodeResources"
run_check
verdict a_stapled_ticket_at_contents_coderesources_passes 0 '!check-bundle: layout:'

# SOURCE.txt: one line, "<repository URL> <tag v<version> or full commit id>".
release_copy a_release_check_requires_source_txt
rm "$(licenses_of)/SOURCE.txt"
run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version"
verdict a_release_check_requires_source_txt 1 \
    'check-bundle: licences: Contents/Resources/licenses/SOURCE.txt is missing (a release bundle carries it)'

fresh outside_a_release_source_txt_may_be_absent
rm "$(licenses_of)/SOURCE.txt"
run_check
verdict outside_a_release_source_txt_may_be_absent 0 '!check-bundle: licences:' \
    'check-bundle: note: licence files: no SOURCE.txt (not a release check)'

# source_case <case> <want> <file content, printf format>
source_case() {
    release_copy "$1"
    # shellcheck disable=SC2059 # the content is the case's format
    printf "$3" >"$(licenses_of)/SOURCE.txt"
    run_check --workspace-manifest "$workspace" --release --extension-version "$extension_version"
    if [[ $2 == 0 ]]; then
        verdict "$1" 0 '!check-bundle: licences:'
    else
        verdict "$1" 1 'check-bundle: licences: Contents/Resources/licenses/SOURCE.txt is not one line'
    fi
}
source_case source_txt_naming_the_tag_of_the_version_passes 0 "$repository_url v0.0.1\n"
commit_id=$(printf 'a%.0s' {1..40})
# A commit id names a build without a tag; a release names its tag.
fresh source_txt_naming_a_full_commit_passes
printf '%s %s\n' "$repository_url" "$commit_id" >"$(licenses_of)/SOURCE.txt"
run_check
verdict "source_txt_naming_a_full_commit_passes (without --release)" 0 '!check-bundle: licences:'
source_case a_release_check_refuses_a_commit_id 1 "$repository_url $commit_id\n"
source_case source_txt_with_a_second_unterminated_line_fails 1 "$repository_url v0.0.1\nextra"
source_case source_txt_with_a_nul_byte_fails 1 "$repository_url v0.0.1\0\n"
fresh outside_a_release_a_stale_tag_fails
printf '%s v0.0.2\n' "$repository_url" >"$(licenses_of)/SOURCE.txt"
run_check
verdict outside_a_release_a_stale_tag_fails 1 'check-bundle: licences: Contents/Resources/licenses/SOURCE.txt is not one line'
source_case source_txt_naming_another_version_fails 1 "$repository_url v0.0.2\n"
source_case source_txt_naming_a_short_commit_fails 1 "$repository_url abcdef0\n"
source_case source_txt_naming_another_repository_fails 1 "https://github.com/someone/garim v0.0.1\n"
source_case source_txt_of_two_lines_fails 1 "$repository_url v0.0.1\n$repository_url v0.0.1\n"
source_case source_txt_with_crlf_fails 1 "$repository_url v0.0.1\r\n"
source_case source_txt_without_its_newline_fails 1 "$repository_url v0.0.1"
source_case source_txt_with_a_third_field_fails 1 "$repository_url v0.0.1 extra\n"
source_case an_empty_source_txt_fails 1 ""

# ---- cases: the "not running" picture in the extension ------------------

fresh a_picture_with_an_alpha_channel_passes
png_header 1280 720 8 6 >"$app/$picture_place"
run_check
verdict a_picture_with_an_alpha_channel_passes 0 '!check-bundle: not-running:'

fresh a_missing_picture_fails
rm "$app/$picture_place"
run_check
verdict a_missing_picture_fails 1 "check-bundle: not-running: $picture_place is missing"

fresh a_picture_that_is_a_directory_fails
rm "$app/$picture_place"
mkdir "$app/$picture_place"
run_check
verdict a_picture_that_is_a_directory_fails 1 "check-bundle: not-running: $picture_place is not a regular file"

fresh a_linked_picture_fails
mv "$app/$picture_place" "$ext/Contents/Resources/other.png"
ln -s other.png "$app/$picture_place"
run_check
verdict a_linked_picture_fails 1 "check-bundle: not-running: $picture_place is not a regular file" \
    'check-bundle: layout: symbolic link'

for picture_case in 'a_picture_of_another_size_fails 640 720 8 2' 'a_picture_of_another_height_fails 1280 721 8 2' \
    'a_palette_picture_fails 1280 720 8 3' 'a_sixteen_bit_picture_fails 1280 720 16 2' \
    'a_grey_scale_picture_fails 1280 720 8 0' 'a_grey_scale_picture_with_alpha_fails 1280 720 8 4'; do
    read -r picture_name width height depth colour <<<"$picture_case"
    fresh "$picture_name"
    png_header "$width" "$height" "$depth" "$colour" >"$app/$picture_place"
    run_check
    verdict "$picture_name" 1 \
        "check-bundle: not-running: $picture_place is not a PNG of 1280x720, 8-bit RGB or RGBA (colour type 2 or 6)"
done

fresh a_picture_that_is_no_png_fails
printf 'GIF89a fixture bytes, more than twenty-six of them' >"$app/$picture_place"
run_check
verdict a_picture_that_is_no_png_fails 1 "check-bundle: not-running: $picture_place is not a PNG of 1280x720"

fresh a_picture_shorter_than_its_header_fails
# Written whole and then cut, not piped into head: head leaves after 25
# bytes, and the writer's last byte would then end it with SIGPIPE.
png_header 1280 720 8 2 >"$tmp/cases/a_picture_shorter_than_its_header_fails/header"
head -c 25 "$tmp/cases/a_picture_shorter_than_its_header_fails/header" >"$app/$picture_place"
run_check
verdict a_picture_shorter_than_its_header_fails 1 "check-bundle: not-running: $picture_place is not a PNG of 1280x720"

fresh a_picture_equal_to_the_given_file_passes
png_header 1280 720 8 2 >"$tmp/cases/a_picture_equal_to_the_given_file_passes/given.png"
run_check --not-running "$tmp/cases/a_picture_equal_to_the_given_file_passes/given.png"
verdict a_picture_equal_to_the_given_file_passes 0 '!check-bundle: not-running:'

fresh a_picture_other_than_the_given_file_fails
{ png_header 1280 720 8 2; printf 'more'; } >"$tmp/cases/a_picture_other_than_the_given_file_fails/given.png"
run_check --not-running "$tmp/cases/a_picture_other_than_the_given_file_fails/given.png"
verdict a_picture_other_than_the_given_file_fails 1 \
    "check-bundle: not-running: $picture_place is not the file --not-running names"

fresh a_missing_given_picture_is_bad_usage
run_check --not-running "$tmp/cases/a_missing_given_picture_is_bad_usage/no-such.png"
verdict a_missing_given_picture_is_bad_usage 64

fresh a_given_picture_without_a_value_is_bad_usage
run_check --not-running
verdict a_given_picture_without_a_value_is_bad_usage 64

# The picture's camera-off glyph is Lucide's `video-off`: a bundle that carries it
# carries Lucide's licence and THIRD_PARTY.md.
for picture_licence in assets/icons/LICENSE THIRD_PARTY.md; do
    fresh "the_picture_needs_its_licence_${picture_licence//\//_}"
    rm "$app/Contents/Resources/licenses/$picture_licence"
    run_check
    verdict "the_picture_needs_its_licence ($picture_licence missing)" 1 \
        "check-bundle: not-running: the extension carries the not-running picture, so Contents/Resources/licenses/$picture_licence must be there and not empty"
    fresh "the_picture_needs_its_licence_${picture_licence//\//_}_empty"
    : >"$app/Contents/Resources/licenses/$picture_licence"
    run_check
    verdict "the_picture_needs_its_licence ($picture_licence empty)" 1 \
        "check-bundle: not-running: the extension carries the not-running picture, so Contents/Resources/licenses/$picture_licence must be there and not empty"
done

# ---- cases: bundle-host.sh, with the real repository's model and licences --

bundle=$scripts/bundle-host.sh
repository=$(cd "$scripts/../../.." && pwd)

# run_bundle [arguments...]
run_bundle() {
    status=0
    out=$("$bundle" "$@" 2>&1) || status=$?
}

cp "$extension_src/Contents/Info.plist" "$tmp/parts/extension-plist-before"
run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --out "$tmp/HostBundle"
bundle_log=$out
if [[ $status -eq 0 ]]; then
    app=$tmp/HostBundle/Garim.app
    status=0
    out=$("$check" "$app" --manifest "$repository/models/MANIFEST.toml" --i18n "$repository/i18n" 2>&1) ||
        status=$?
fi
verdict the_assembled_fixture_passes_the_check 0 '!check-bundle: note: usage:'

# The assembled extension holds the repository's picture, byte for byte,
# and the check with --not-running (release.sh's) passes on it.
status=0
out=""
cmp -s "$repository/assets/not-running/not-running.png" "$tmp/HostBundle/Garim.app/$picture_place" || status=999
[[ ! -e $extension_src/Contents/Resources ]] || status=998
if [[ $status -eq 0 ]]; then
    out=$("$check" "$tmp/HostBundle/Garim.app" --manifest "$repository/models/MANIFEST.toml" \
        --not-running "$repository/assets/not-running/not-running.png" 2>&1) || status=$?
fi
verdict bundle_host_copies_the_not_running_picture_into_the_extension 0

# The licence page and the source line are inputs given to the assembly;
# the model cards come from the repository.
printf '<html><body><p>%s</p></body></html>\n' "$page_mark" >"$tmp/parts/THIRD_PARTY_LICENSES.html"
run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --third-party-licences "$tmp/parts/THIRD_PARTY_LICENSES.html" \
    --source "$repository_url v0.0.1" --out "$tmp/with-page/HostBundle"
with_page=$tmp/with-page/HostBundle/Garim.app/Contents/Resources/licenses
if [[ $status -eq 0 ]]; then
    cmp -s "$tmp/parts/THIRD_PARTY_LICENSES.html" "$with_page/THIRD_PARTY_LICENSES.html" || status=999
    app=$tmp/with-page/HostBundle/Garim.app
    run_check_status=0
    out=$("$check" "$app" --manifest "$repository/models/MANIFEST.toml" 2>&1) || run_check_status=$?
    [[ $run_check_status -eq 0 ]] || status=$run_check_status
fi
verdict bundle_host_puts_the_page_under_licenses 0 '!check-bundle: note: licence files'

status=0
out=""
[[ $(cat "$with_page/SOURCE.txt" 2>&1) == "$repository_url v0.0.1" &&
    $(wc -l <"$with_page/SOURCE.txt" | tr -d ' ') == 1 ]] || status=999
verdict bundle_host_writes_the_source_line 0

status=0
out=""
for model in yunet face_landmarks_detector selfie_segmenter_landscape selfie_multiclass; do
    cmp -s "$repository/models/$model/MODEL_CARD.md" "$with_page/models/$model/MODEL_CARD.md" || status=999
done
verdict bundle_host_copies_the_model_cards 0

status=0
out=""
cmp -s "$repository/assets/icon/Garim.icns" "$tmp/with-page/HostBundle/Garim.app/Contents/Resources/Garim.icns" || status=999
verdict bundle_host_copies_the_icon 0

status=0
out=""
cmp -s "$agent_plist" "$tmp/with-page/HostBundle/Garim.app/Contents/Library/LaunchAgents/$agent_name" || status=999
verdict bundle_host_copies_the_agent 0

run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --out "$tmp/no-agent/HostBundle"
[[ ! -e $tmp/no-agent/HostBundle ]] || status=999
verdict bundle_host_requires_the_agent 64 'bundle-host: --agent is required'

run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$tmp/parts/no-such.plist" --out "$tmp/no-agent/HostBundle"
[[ ! -e $tmp/no-agent/HostBundle ]] || status=999
verdict bundle_host_refuses_an_agent_that_is_not_a_file 64 \
    "bundle-host: --agent $tmp/parts/no-such.plist is not a file"

mkdir -p "$tmp/parts/a-directory"
: >"$tmp/parts/empty.html"
for page in "$tmp/parts/a-directory" "$tmp/parts/empty.html" "$tmp/parts/no-such.html"; do
    run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
        --plist "$host_plist" --agent "$agent_plist" --third-party-licences "$page" --out "$tmp/refused-page/HostBundle"
    [[ ! -e $tmp/refused-page/HostBundle ]] || status=999
    verdict "bundle_host_refuses_a_page_that_is_not_a_file ($(basename "$page"))" 64 \
        "bundle-host: --third-party-licences $page is not a file that holds something"
done

run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --source "$repository_url v0.0.1"$'\n'"$repository_url v0.0.2" \
    --out "$tmp/refused-source/HostBundle"
[[ ! -e $tmp/refused-source/HostBundle ]] || status=999
verdict bundle_host_refuses_a_source_of_two_lines 64 'bundle-host: --source must be one line'

# A copy of bundle-host.sh in a tree of its own, which it takes for the
# repository: the segmenter's directory holds two .onnx files, the others
# one each. The script stops before it writes anything.
two_onnx_tree=$tmp/two-onnx-tree
mkdir -p "$two_onnx_tree/platform/macos/scripts"
cp "$bundle" "$scripts/usage-string.sh" "$two_onnx_tree/platform/macos/scripts/"
for model in yunet face_landmarks_detector selfie_segmenter_landscape selfie_multiclass; do
    mkdir -p "$two_onnx_tree/models/$model"
    echo "fixture $model" >"$two_onnx_tree/models/$model/$model.onnx"
done
echo 'fixture second file' >"$two_onnx_tree/models/selfie_segmenter_landscape/second.onnx"
status=0
out=$("$two_onnx_tree/platform/macos/scripts/bundle-host.sh" --host "$bin/main" --runtime-dir "$runtime_dir" \
    --extension "$extension_src" --plist "$host_plist" --agent "$agent_plist" --out "$tmp/two-onnx/HostBundle" 2>&1) || status=$?
[[ ! -e $tmp/two-onnx/HostBundle ]] || status=999
verdict bundle_host_refuses_two_onnx_files_in_a_model_directory 1 \
    'bundle-host: models/selfie_segmenter_landscape must hold exactly one .onnx file' '!models/yunet'

# fluent_text <language>: the message's text in the repository's fluent
# file, read here with sed and not with usage-string.sh; trailing spaces
# are dropped, as Fluent drops them.
fluent_text() {
    sed -n -e '/^camera-usage-description = /{' -e 's/^camera-usage-description = //' -e 's/ *$//' -e p -e '}' \
        "$repository/i18n/$1/macos.ftl"
}
# usage_value <file>: NSCameraUsageDescription of a plist or .strings file.
usage_value() { plutil -extract NSCameraUsageDescription raw -o - "$1" 2>&1; }

assembled=$tmp/HostBundle/Garim.app
status=0
out=""
repository_languages=$("$scripts/languages.sh" "$repository/i18n") || status=999
while IFS= read -r language; do
    [[ -n $(fluent_text "$language") ]] || status=999
    [[ $(usage_value "$assembled/Contents/Resources/$language.lproj/InfoPlist.strings") == "$(fluent_text "$language")" ]] ||
        status=999
done <<<"$repository_languages"
# The bundle's localisations are exactly the listed languages.
assembled_languages=$(cd "$assembled/Contents/Resources" && for d in *.lproj; do printf '%s\n' "${d%.lproj}"; done |
    LC_ALL=C sort)
[[ -n $repository_languages && $assembled_languages == "$repository_languages" ]] || status=999
[[ $(usage_value "$assembled/Contents/Info.plist") == "$(fluent_text en)" ]] || status=999
verdict the_assembled_bundle_holds_the_ftl_texts 0

status=0
out=$bundle_log
usage_logs=()
while IFS= read -r language; do
    usage_logs+=("bundle-host: $(shasum -a 256 "$repository/i18n/$language/macos.ftl")")
done <<<"$repository_languages"
verdict bundle_host_logs_every_usage_file 0 "${usage_logs[@]}"

# The extension's usage text: the message's text in the repository's file,
# read here with sed, set in the host bundle's copy of the extension; the
# plist stays XML and the source extension is not written.
extension_fluent=$repository/i18n/en/macos-extension.ftl
status=0
out=""
expected=$(sed -n -e '/^extension-usage-description = /{' -e 's/^extension-usage-description = //' \
    -e 's/ *$//' -e p -e '}' "$extension_fluent")
assembled_extension_plist=$assembled/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist
[[ -n $expected && $(plutil -extract NSSystemExtensionUsageDescription raw -o - "$assembled_extension_plist" 2>&1) == "$expected" ]] ||
    status=999
[[ $(head -c 5 "$assembled_extension_plist") == '<?xml' ]] || status=999
verdict bundle_host_sets_the_extensions_usage_text_from_the_fluent_file 0

status=0
cmp -s "$tmp/parts/extension-plist-before" "$extension_src/Contents/Info.plist" || status=999
verdict bundle_host_leaves_the_source_extension_as_it_was 0

status=0
out=$bundle_log
verdict bundle_host_logs_the_extension_usage_file 0 \
    "bundle-host: $(shasum -a 256 "$extension_fluent")"

# A repository whose i18n holds only the two macos.ftl files: every other
# entry is a link to the real repository's, so the real file is never moved
# or edited. assets/ is a copy, since package_asset_licences.sh walks it
# with find, which does not follow a link. bundle-host.sh finds the
# repository from its own path, spelt as cd and pwd spell it.
mkdir -p "$tmp/fake-repository/i18n/en" "$tmp/fake-repository/i18n/ko"
fake=$(cd "$tmp/fake-repository" && pwd)
for entry in "$repository"/* "$repository"/.[!.]*; do
    case $(basename "$entry") in i18n | assets) continue ;; esac
    [[ -e $entry ]] || continue
    ln -s "$entry" "$fake/$(basename "$entry")"
done
cp -R "$repository/assets" "$fake/assets"
for language in en ko; do cp "$repository/i18n/$language/macos.ftl" "$fake/i18n/$language/"; done
# run_fake_bundle: the fake repository's bundle-host.sh.
run_fake_bundle() {
    status=0
    out=$("$fake/platform/macos/scripts/bundle-host.sh" --host "$bin/main" --runtime-dir "$runtime_dir" \
        --extension "$extension_src" --plist "$host_plist" --agent "$agent_plist" --out "$tmp/fake-out/HostBundle" 2>&1) || status=$?
}
# A previous bundle at the output place: the refusal comes before the
# assembly removes it.
mkdir -p "$tmp/fake-out/HostBundle/Garim.app"
: >"$tmp/fake-out/HostBundle/Garim.app/marker"
run_fake_bundle
[[ -f $tmp/fake-out/HostBundle/Garim.app/marker ]] || status=999
verdict bundle_host_fails_without_the_extension_usage_file 1 \
    "usage-string.sh: $fake/i18n/en/macos-extension.ftl: cannot be read" '!bundle-host: assembled' \
    '!shasum:'

printf 'other-message = Text.\n' >"$fake/i18n/en/macos-extension.ftl"
run_fake_bundle
verdict bundle_host_fails_when_the_extension_file_holds_another_message 1 \
    "usage-string.sh: $fake/i18n/en/macos-extension.ftl: line 1: a line the extractor does not read" \
    '!bundle-host: assembled'

# The languages are the fake repository's i18n directories. Each one's text
# is read before the old bundle is removed, and a third language gets its
# folder. The extension's file is valid again from here on.
cp "$repository/i18n/en/macos-extension.ftl" "$fake/i18n/en/macos-extension.ftl"
fake_app=$tmp/fake-out/HostBundle/Garim.app
: >"$fake_app/marker"
mkdir "$fake/i18n/qaa"
printf 'camera-usage-description = a {b}\n' >"$fake/i18n/qaa/macos.ftl"
run_fake_bundle
[[ -f $fake_app/marker ]] || status=999
verdict bundle_host_fails_on_a_refused_usage_text_before_it_removes_the_old_bundle 1 \
    "usage-string.sh: $fake/i18n/qaa/macos.ftl:" '!bundle-host: assembled'

printf 'camera-usage-description = A third language.\n' >"$fake/i18n/qaa/macos.ftl"
run_fake_bundle
[[ $status -ne 0 || $(usage_value "$fake_app/Contents/Resources/qaa.lproj/InfoPlist.strings") == 'A third language.' ]] ||
    status=999
verdict bundle_host_carries_a_third_language 0 'bundle-host: assembled'
rm -r "$fake/i18n/qaa"

mkdir -p "$fake_app"
: >"$fake_app/marker"
mkdir "$fake/i18n/qab"
run_fake_bundle
[[ -f $fake_app/marker ]] || status=999
verdict bundle_host_fails_on_a_language_without_its_usage_file 1 "languages.sh: $fake/i18n/qab" \
    '!bundle-host: assembled'
rmdir "$fake/i18n/qab"

# Which localisation CoreFoundation picks for a system language, and the
# text it holds. Fails, never skips, when swift cannot run.
status=0
out=$(xcrun swift "$scripts/tests/localization.swift" "$assembled" 2>&1) || status=$?
# The de rows hold while the repository ships German; qaa is a language no
# bundle carries, which falls back to English.
expected=$(printf '%s\t%s\t%s\n' ko-KR ko "$(fluent_text ko)" ko ko "$(fluent_text ko)" \
    en-US en "$(fluent_text en)" de-DE de "$(fluent_text de)" de-AT de "$(fluent_text de)" \
    qaa en "$(fluent_text en)")
[[ $status -ne 0 || $out == "$expected" ]] || status=999
verdict the_bundle_gives_each_system_its_language 0

run_bundle --host "" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --out "$tmp/HostBundle"
verdict an_empty_argument_is_refused 64 '--host'

run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --out "$tmp/Elsewhere"
verdict an_out_directory_named_otherwise_is_refused 64 'HostBundle'
[[ ! -e $tmp/Elsewhere ]] || {
    echo "FAIL an_out_directory_named_otherwise_is_refused (it wrote $tmp/Elsewhere)"
    failures=$((failures + 1))
}

# The removal of an old bundle never leaves the named place: a linked
# HostBundle or Garim.app is refused and what it points at stays as it was.
mkdir -p "$tmp/victim/Garim.app" "$tmp/linked-out"
: >"$tmp/victim/Garim.app/marker"
ln -s "$tmp/victim" "$tmp/linked-out/HostBundle"
run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --out "$tmp/linked-out/HostBundle"
[[ -f $tmp/victim/Garim.app/marker ]] || status=999
verdict a_host_bundle_symlink_is_refused 64

mkdir -p "$tmp/victim2/Garim.app" "$tmp/linked-app/HostBundle"
: >"$tmp/victim2/Garim.app/marker"
ln -s "$tmp/victim2/Garim.app" "$tmp/linked-app/HostBundle/Garim.app"
run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --agent "$agent_plist" --out "$tmp/linked-app/HostBundle"
[[ -f $tmp/victim2/Garim.app/marker && -L $tmp/linked-app/HostBundle/Garim.app ]] || status=999
verdict a_linked_garim_app_is_refused 64

# ---- cases: bundle-host.sh carries a model's NOTICE -----------------------

# What the real models/ holds as NOTICE, per model: its SHA-256, or a word.
# Compared again after the cases, which must never write into it.
real_notices() {
    local model f
    for model in "${notice_models[@]}"; do
        f=$repository/models/$model/NOTICE
        if [[ -f $f ]]; then
            shasum -a 256 "$f"
        elif [[ -e $f || -L $f ]]; then
            echo "$f present, not a file"
        else
            echo "$f absent"
        fi
    done
}
real_notices_before=$(real_notices)

# A tree of its own that bundle-host.sh takes for the repository: every
# top-level entry linked to the real repository's except models/ and
# assets/; assets/ is a copy (package_asset_licences.sh walks it with find,
# which does not follow a starting link). models/ is a real directory, and
# each model's a real directory whose entries link to the repository's
# files, a NOTICE never linked, so a NOTICE written here can never land in
# the real models/.
mkdir "$tmp/notice-repo"
notice_repo=$(cd "$tmp/notice-repo" && pwd)
for entry in "$repository"/* "$repository"/.[!.]*; do
    case $(basename "$entry") in models | assets) continue ;; esac
    [[ -e $entry ]] || continue
    ln -s "$entry" "$notice_repo/$(basename "$entry")"
done
cp -R "$repository/assets" "$notice_repo/assets"
mkdir "$notice_repo/models"
ln -s "$repository/models/MANIFEST.toml" "$notice_repo/models/MANIFEST.toml"
notice_tree_ok=1
for model in "${notice_models[@]}"; do
    if [[ -L $notice_repo/models || -L $notice_repo/models/$model || -e $notice_repo/models/$model ]]; then
        notice_tree_ok=0
        continue
    fi
    mkdir "$notice_repo/models/$model"
    for f in "$repository/models/$model"/*; do
        [[ $(basename "$f") != NOTICE ]] || continue
        ln -s "$f" "$notice_repo/models/$model/$(basename "$f")"
    done
done
notice_model=face_landmarks_detector
notice_target=$notice_repo/models/$notice_model/NOTICE
# notice_writable: neither models/ nor the model's directory is a link.
notice_writable() { [[ $notice_tree_ok -eq 1 && ! -L $notice_repo/models && ! -L $notice_repo/models/$notice_model ]]; }

# assemble_notice_tree <.../HostBundle>: the tree's own bundle-host.sh,
# called by the tree's spelling so that its root is the tree.
assemble_notice_tree() {
    status=0
    out=$("$notice_repo/platform/macos/scripts/bundle-host.sh" --host "$bin/main" --runtime-dir "$runtime_dir" \
        --extension "$extension_src" --plist "$host_plist" --agent "$agent_plist" --out "$1" 2>&1) || status=$?
}
# check_notice_tree <Garim.app>: the check with the tree's manifest and i18n.
check_notice_tree() {
    status=0
    out=$("$check" "$1" --manifest "$notice_repo/models/MANIFEST.toml" --i18n "$notice_repo/i18n" 2>&1) ||
        status=$?
}

notice_app=$tmp/notice-out/HostBundle/Garim.app
notice_licenses=$notice_app/Contents/Resources/licenses/models
status=999
out="the tree could not be written safely"
if notice_writable && [[ ! -L $notice_target && ! -e $notice_target ]]; then
    echo 'fixture notice' >"$notice_target"
    assemble_notice_tree "$tmp/notice-out/HostBundle"
    if [[ $status -eq 0 ]]; then
        # cmp is what proves the assembly's root was the tree.
        cmp -s "$notice_target" "$notice_licenses/$notice_model/NOTICE" || status=999
        for model in "${notice_models[@]}"; do
            [[ $model == "$notice_model" || ! -e $notice_licenses/$model/NOTICE ]] || status=999
        done
    fi
    if [[ $status -eq 0 ]]; then check_notice_tree "$notice_app"; fi
fi
notice_copied=0
[[ $status -ne 0 ]] || notice_copied=1
verdict bundle_host_copies_a_model_notice_when_the_tree_has_one 0 '!check-bundle: licences:'

# Meaningful only on the bundle the case above found good.
if [[ $notice_copied -eq 1 && -f $notice_licenses/$notice_model/NOTICE ]]; then
    rm "$notice_licenses/$notice_model/NOTICE"
    check_notice_tree "$notice_app"
else
    status=999
    out="the assembly case above did not pass"
fi
verdict "bundle_host_copies_a_model_notice_when_the_tree_has_one (removed from the bundle)" 1 \
    "check-bundle: licences: Contents/Resources/licenses/models/$notice_model/NOTICE is missing"

status=999
out="the tree could not be written safely"
if notice_writable && [[ ! -L $notice_target && -f $notice_target ]]; then
    : >"$notice_target"
    assemble_notice_tree "$tmp/notice-out-empty/HostBundle"
    if [[ $status -eq 0 ]]; then check_notice_tree "$tmp/notice-out-empty/HostBundle/Garim.app"; fi
fi
verdict an_empty_notice_in_the_tree_fails_the_assembled_bundle 1 \
    "check-bundle: licences: Contents/Resources/licenses/models/$notice_model/NOTICE is empty"

status=0
out=$(real_notices)
[[ $out == "$real_notices_before" ]] || status=999
verdict the_real_models_notices_are_untouched 0

# ---- cases: languages.sh, the list of the bundle's languages ---------------

languages=$scripts/languages.sh
language_root=$tmp/languages
# run_languages [arguments...]: $listed is what it printed on stdout, $out
# what it printed on stderr.
run_languages() {
    status=0
    listed=$("$languages" "$@" 2>"$tmp/languages.err") || status=$?
    out=$(cat "$tmp/languages.err")
}
# language_tree <name> [tag...]: $language_root/<name> holding <tag>/macos.ftl
# for each tag; $tree is its path.
language_tree() {
    local tag
    tree=$language_root/$1
    shift
    mkdir -p "$tree"
    for tag; do
        mkdir -p "$tree/$tag"
        echo 'camera-usage-description = Text.' >"$tree/$tag/macos.ftl"
    done
}
# languages_fail <case> <directory> <message>: refused with exit 1 and the
# message on stderr, nothing on stdout.
languages_fail() {
    run_languages "$2"
    [[ -z $listed ]] || status=999
    verdict "$1" 1 "$3"
}

run_languages "$repository/i18n"
expected=$(cd "$repository/i18n" && for d in */; do printf '%s\n' "${d%/}"; done | LC_ALL=C sort)
if [[ -z $expected || $listed != "$expected" ]] || ! grep -qx en <<<"$listed"; then status=999; fi
verdict languages_lists_the_repositorys_directories 0

language_tree script-region en sr-Latn pt-BR zh-Hant-TW
run_languages "$tree"
[[ $listed == $'en\npt-BR\nsr-Latn\nzh-Hant-TW' ]] || status=999
verdict languages_accepts_script_and_region 0

language_tree no-ftl en ko
rm "$tree/ko/macos.ftl"
languages_fail languages_refuses_a_directory_without_macos_ftl "$tree" \
    "languages.sh: $tree/ko/macos.ftl: missing or not a regular file"

language_tree linked-dir en
language_tree linked-dir-target ko
ln -s "$language_root/linked-dir-target/ko" "$language_root/linked-dir/ko"
tree=$language_root/linked-dir
languages_fail languages_refuses_a_linked_directory "$tree" "languages.sh: $tree/ko: a symbolic link"

language_tree linked-ftl en ko
rm "$tree/ko/macos.ftl"
ln -s ../en/macos.ftl "$tree/ko/macos.ftl"
languages_fail languages_refuses_a_linked_macos_ftl "$tree" \
    "languages.sh: $tree/ko/macos.ftl: missing or not a regular file"

language_tree linked-root-target en ko
ln -s "$tree" "$language_root/linked-root"
run_languages "$language_root/linked-root"
[[ $listed == $'en\nko' ]] || status=999
verdict languages_reads_a_linked_root 0

# Each tree holds only the refused name (a case-insensitive volume would
# take EN and en for one directory); its entry is refused before English is
# looked for.
i=0
for name in EN en_US zh-hans pt-br Base x-foo en- es-419 'a b'; do
    i=$((i + 1))
    language_tree "no-tag-$i" "$name"
    languages_fail "languages_refuses_a_name_that_is_no_tag ($name)" "$tree" \
        "languages.sh: $tree/$name: not a language tag Garim's bundle can carry"
done
# A name with a newline: the message is matched from where its name ends.
language_tree no-tag-newline $'en\nx'
languages_fail languages_refuses_a_name_that_is_no_tag_with_a_newline "$tree" \
    ": not a language tag Garim's bundle can carry"

language_tree plain-file en
echo 'fixture' >"$tree/README"
languages_fail languages_refuses_a_plain_file "$tree" "languages.sh: $tree/README: not a directory"

language_tree hidden-file en
echo 'fixture' >"$tree/.DS_Store"
run_languages "$tree"
[[ $listed == en ]] || status=999
verdict languages_skips_a_hidden_file 0

for name in .git ..hidden; do
    language_tree "hidden-dir$name" en
    mkdir "$tree/$name"
    languages_fail "languages_refuses_a_hidden_directory ($name)" "$tree" \
        "languages.sh: $tree/$name: a hidden entry that is not a plain file"
done

language_tree no-english ko de
languages_fail languages_refuses_an_i18n_without_english "$tree" "languages.sh: $tree: no en"

languages_fail languages_refuses_a_missing_directory "$language_root/no-such" \
    "languages.sh: $language_root/no-such: cannot be read"

language_tree unlisted en
chmod 000 "$tree"
languages_fail languages_refuses_a_directory_it_cannot_list "$tree" "languages.sh: $tree: cannot be read"
chmod 755 "$tree"

run_languages
[[ -z $listed ]] || status=999
verdict "languages_bad_usage_is_64 (no argument)" 64 'usage:'
run_languages "$tree" "$tree"
[[ -z $listed ]] || status=999
verdict "languages_bad_usage_is_64 (two)" 64 'usage:'
run_languages ""
[[ -z $listed ]] || status=999
verdict "languages_bad_usage_is_64 (empty)" 64 'usage:'

# ---- cases: usage-string.sh, the reader of the usage description ---------

usage_string=$scripts/usage-string.sh
mkdir -p "$tmp/ftl"

# extract <case> <content>: usage-string.sh on a file holding exactly
# <content>; $out is what it printed on both streams.
extract() {
    printf '%s' "$2" >"$tmp/ftl/$1.ftl"
    status=0
    out=$("$usage_string" "$tmp/ftl/$1.ftl" 2>&1) || status=$?
}
# text_is <text>: $out is exactly <text>, else $status is 999.
text_is() { [[ $out == "$1" ]] || status=999; }

extract the_usage_string_is_read_from_one_line $'camera-usage-description = Garim covers faces.\n'
text_is 'Garim covers faces.'
verdict the_usage_string_is_read_from_one_line 0

extract trailing_spaces_are_dropped_as_fluent_drops_them $'camera-usage-description = Text.   \n'
text_is 'Text.'
verdict trailing_spaces_are_dropped_as_fluent_drops_them 0

extract comments_and_blank_lines_are_allowed \
    $'# one\n## two\n### three\n#\n\ncamera-usage-description = Text.\n\n# after\n'
text_is 'Text.'
verdict comments_and_blank_lines_are_allowed 0

status=0
out=$("$usage_string" 2>&1) || status=$?
verdict the_extractor_without_a_file_is_usage 64 'usage:'

# extract_fails <case> <content> <reason words>: the file is refused with
# exit 1 and the reason, on one line naming the extractor and the file.
extract_fails() {
    extract "$1" "$2"
    verdict "$1" 1 "usage-string.sh: $tmp/ftl/$1.ftl: " "$3"
}
not_read='a line the extractor does not read'
extract_fails a_missing_message $'# only a comment\n' 'no camera-usage-description message'
extract_fails a_message_twice $'camera-usage-description = A\ncamera-usage-description = B\n' 'more than once'
extract_fails an_empty_message $'camera-usage-description =   \n' 'the text is empty'
extract_fails a_continuation_line $'camera-usage-description = A\n    continued\n' "line 2: $not_read"
extract_fails a_continuation_after_a_blank_line $'camera-usage-description = A\n\n    continued\n' "line 3: $not_read"
extract_fails an_attribute_line $'camera-usage-description = A\n    .title = T\n' "line 2: $not_read"
extract_fails another_message_in_the_file $'other = B\ncamera-usage-description = A\n' "line 1: $not_read"
extract_fails an_id_that_starts_with_the_usage_id \
    $'camera-usage-description-extra = B\ncamera-usage-description = A\n' "line 1: $not_read"
extract_fails a_comment_without_a_space $'#text\ncamera-usage-description = A\n' "line 1: $not_read"
extract_fails a_placeable $'camera-usage-description = A { $name }\n' 'holds { or }'
extract_fails a_tab_in_the_text $'camera-usage-description = A\tB\n' 'a control character'
extract_fails a_trailing_tab_fails $'camera-usage-description = A\t\n' 'a control character'
extract_fails two_spaces_after_the_equals_sign $'camera-usage-description =  A\n' 'starts with a space or a tab'
extract_fails no_space_around_the_equals_sign $'camera-usage-description=A\n' "line 1: $not_read"
extract_fails a_carriage_return_in_the_message $'camera-usage-description = A\r\n' 'a control character'
extract_fails a_carriage_return_on_another_line $'# a comment\r\ncamera-usage-description = A\n' "line 1: $not_read"
extract_fails a_byte_order_mark $'\xef\xbb\xbfcamera-usage-description = A\n' 'starts with a byte-order mark'
extract_fails invalid_utf8 $'camera-usage-description = A\xff\n' 'not valid UTF-8'
extract_fails a_bidi_override $'camera-usage-description = A\xe2\x80\xaeB\n' 'a bidi control or a zero-width space'
extract_fails a_bidi_isolate $'camera-usage-description = A\xe2\x81\xa6B\n' 'a bidi control or a zero-width space'
extract_fails a_zero_width_space $'camera-usage-description = A\xe2\x80\x8bB\n' 'a bidi control or a zero-width space'

# A shell string cannot hold a NUL byte, so this file is written apart.
printf '# a\0b\ncamera-usage-description = A\n' >"$tmp/ftl/nul.ftl"
status=0
out=$("$usage_string" "$tmp/ftl/nul.ftl" 2>&1) || status=$?
verdict a_nul_byte_elsewhere_in_the_file 1 'a NUL byte'

# The second form, usage-string.sh <ftl> <InfoPlist.strings>, writes the
# .strings file that bundle-host.sh puts into each .lproj.
# write_strings_from <case> <content>: the .strings file of a fluent file
# holding <content>, at $strings.
write_strings_from() {
    printf '%s' "$2" >"$tmp/ftl/$1.ftl"
    strings=$tmp/ftl/$1.strings
    status=0
    out=$("$usage_string" "$tmp/ftl/$1.ftl" "$strings" 2>&1) || status=$?
}

# macOS's iconv lets this code point through; the written file does not lint.
write_strings_from a_code_point_above_10ffff_fails_the_assembly_step \
    $'camera-usage-description = A\xf4\x90\x80\x80\n'
[[ ! -e $strings ]] || status=999
verdict a_code_point_above_10ffff_fails_the_assembly_step 1 'does not pass plutil -lint'

status=0
out=$("$usage_string" "$repository/i18n/ko/macos.ftl" "$tmp/ftl/ko.strings" 2>&1) || status=$?
[[ -n $(fluent_text ko) && $(usage_value "$tmp/ftl/ko.strings") == "$(fluent_text ko)" ]] || status=999
verdict the_korean_text_round_trips_byte_for_byte 0

quoted='Say "hi" \ and \" and \\n end'
write_strings_from a_text_with_quotes_and_backslashes_round_trips \
    "camera-usage-description = $quoted"$'\n'
[[ $(usage_value "$strings") == "$quoted" ]] || status=999
verdict a_text_with_quotes_and_backslashes_round_trips 0

# The plist's value goes in as bundle-host.sh puts it: read from the
# English .strings file and given to plutil -replace, never as XML text.
marked='A & <b>c</b> > d; %s %%'
write_strings_from a_text_with_ampersand_and_angle_brackets_round_trips_in_the_plist \
    "camera-usage-description = $marked"$'\n'
cp "$host_plist" "$tmp/ftl/Info.plist"
plutil -replace NSCameraUsageDescription -string "$(usage_value "$strings")" "$tmp/ftl/Info.plist"
[[ $(usage_value "$tmp/ftl/Info.plist") == "$marked" ]] || status=999
verdict a_text_with_ampersand_and_angle_brackets_round_trips_in_the_plist 0

# --message <name>: the print form reads the named message instead of
# camera-usage-description, under every rule of the file.
# extract_named <case> <name> <content>: like extract, with --message <name>.
extract_named() {
    printf '%s' "$3" >"$tmp/ftl/$1.ftl"
    status=0
    out=$("$usage_string" --message "$2" "$tmp/ftl/$1.ftl" 2>&1) || status=$?
}
named='extension-usage-description'

extract_named a_named_message_is_printed "$named" $'# a comment\n\nextension-usage-description = Extension text.\n'
text_is 'Extension text.'
verdict a_named_message_is_printed 0

extract_named a_crlf_named_message_is_refused "$named" $'extension-usage-description = Extension text.\r\n'
verdict a_crlf_named_message_is_refused 1 "usage-string.sh: $tmp/ftl/a_crlf_named_message_is_refused.ftl: " \
    'a control character'

extract the_default_message_is_the_camera_text $'camera-usage-description = Camera text.\n'
text_is 'Camera text.'
verdict the_default_message_is_the_camera_text 0

extract_named a_file_holding_another_message_than_the_named_one_is_refused "$named" \
    $'camera-usage-description = Camera text.\n'
verdict a_file_holding_another_message_than_the_named_one_is_refused 1 "line 1: $not_read"

for name in '.*' 'a|b' '' Extension-usage-description 'extension usage'; do
    extract_named a_message_name_that_is_not_an_identifier_is_refused "$name" \
        $'extension-usage-description = Extension text.\n'
    verdict "a_message_name_that_is_not_an_identifier_is_refused ('$name')" 64 'usage:'
done

printf 'camera-usage-description = Camera text.\n' >"$tmp/ftl/write-form.ftl"
status=0
out=$("$usage_string" --message camera-usage-description "$tmp/ftl/write-form.ftl" "$tmp/ftl/write-form.strings" 2>&1) ||
    status=$?
[[ ! -e $tmp/ftl/write-form.strings ]] || status=999
verdict the_write_form_takes_no_message_option 64 'usage:'

status=0
out=$("$usage_string" --message 2>&1) || status=$?
verdict the_message_option_without_a_name_is_usage 64 'usage:'

status=0
out=$("$usage_string" --message "$named" 2>&1) || status=$?
verdict the_message_option_without_a_file_is_usage 64 'usage:'

extract the_default_reader_refuses_a_file_holding_the_extension_message \
    $'extension-usage-description = Extension text.\n'
verdict the_default_reader_refuses_a_file_holding_the_extension_message 1 "line 1: $not_read"

printf 'extension-usage-description = Extension text.\n' >"$tmp/ftl/twice.ftl"
status=0
out=$("$usage_string" --message "$named" --message "$named" "$tmp/ftl/twice.ftl" 2>&1) || status=$?
verdict "the_message_option_given_twice_is_usage (two names)" 64 'usage:'
status=0
out=$("$usage_string" --message "$named" --message 2>&1) || status=$?
verdict "the_message_option_given_twice_is_usage (the second without a name)" 64 'usage:'

extract_named the_refusals_name_the_message_asked_for "$named" $'# only a comment\n'
verdict "the_refusals_name_the_message_asked_for (none)" 1 "no $named message" '!camera-usage-description'
extract_named the_refusals_name_the_message_asked_for "$named" \
    $'extension-usage-description = A\nextension-usage-description = B\n'
verdict "the_refusals_name_the_message_asked_for (twice)" 1 "$named appears more than once" \
    '!camera-usage-description'

# ---- sign.sh: stand-ins for security and codesign -------------------------
#
# Every run of sign.sh below has $stubs first on PATH, so it never reaches
# the real keychain, a real profile's signature or a signing identity.
# The stand-ins append their name and arguments to $SIGN_STUB_LOG. The
# `security` one answers find-identity (with or without a keychain file
# after it) with one made-up Developer ID identity whose hash is the SHA-1
# of a made-up certificate; with SIGN_STUB_INVALID=listed it lists none as
# valid and that one as present but not valid, with SIGN_STUB_INVALID=none
# none at all; and it "decodes"
# a fixture profile by printing it: the fixture profiles are the decoded
# plists, listing that certificate. The `codesign` one signs nothing: it
# remembers the entitlements each path was "signed" with and answers the
# -d queries of sign.sh's verify with what a valid Developer ID signature
# with the hardened runtime and a timestamp would show.

stubs=$tmp/stubs
mkdir -p "$stubs" "$tmp/stub-state" "$tmp/signtmp"
fixture_team=ABCDE12345
printf 'fixture certificate for check-bundle-test.sh\n' >"$tmp/fixture-certificate.der"
fixture_identity=$(shasum -a 1 "$tmp/fixture-certificate.der" | awk '{ print toupper($1) }')

cat >"$stubs/security" <<'EOF'
#!/bin/bash
# check-bundle-test.sh's stand-in for security(1): reads no keychain.
{ printf security; printf ' %s' "$@"; echo; } >>"$SIGN_STUB_LOG"
if [[ ($# -eq 4 || $# -eq 5) && "$1 $2 $3 $4" == "find-identity -v -p codesigning" ]]; then
    if [[ -z $SIGN_STUB_INVALID ]]; then
        printf '  1) %s "Developer ID Application: Example Name (%s)"\n' "$SIGN_STUB_IDENTITY" "$SIGN_STUB_TEAM"
        echo '     1 valid identities found'
    else
        echo '     0 valid identities found'
    fi
elif [[ ($# -eq 3 || $# -eq 4) && "$1 $2 $3" == "find-identity -p codesigning" ]]; then
    if [[ $SIGN_STUB_INVALID == listed ]]; then
        printf '  1) %s "Developer ID Application: Example Name (%s)" (CSSMERR_TP_NOT_TRUSTED)\n' \
            "$SIGN_STUB_IDENTITY" "$SIGN_STUB_TEAM"
        echo '     1 identities found'
    else
        echo '     0 identities found'
    fi
elif [[ $# -eq 4 && "$1 $2 $3" == "cms -D -i" ]]; then
    cat "$4"
else
    exit 1
fi
EOF

cat >"$stubs/codesign" <<'EOF'
#!/bin/bash
# check-bundle-test.sh's stand-in for codesign(1): signs nothing.
{ printf codesign; printf ' %s' "$@"; echo; } >>"$SIGN_STUB_LOG"
target=${!#}
state=$SIGN_STUB_STATE/$(printf '%s' "$target" | shasum -a 1 | cut -c1-40)
case " $* " in
*" --sign "*)
    entitlements=""
    while [[ $# -gt 0 ]]; do
        [[ $1 == --entitlements ]] && entitlements=$2
        shift
    done
    if [[ -n $entitlements ]]; then
        cp "$entitlements" "$state"
        # What the path is signed with: plutil's XML, whose keys are sorted
        # (its JSON's are not), on one line without the plist header.
        plutil -convert xml1 -o - "$entitlements" |
            awk 'NR > 3 && !/^<\/plist>/ { gsub(/^[ \t]+/, ""); line = line $0 }
                 END { print "    entitlements: " line }' >>"$SIGN_STUB_LOG"
    else
        : >"$state"
    fi
    # Makes the signed app fail the check run after signing.
    if [[ -n ${SIGN_STUB_BREAK:-} && $target == *Garim.app ]]; then : >"$target/Contents/MacOS/extra"; fi
    ;;
" --verify "*) ;;
" -d --entitlements - --xml "*) [[ ! -f $state ]] || cat "$state" ;;
" -d --verbose=4 "*)
    {
        echo "Executable=$target"
        echo "CodeDirectory v=20500 size=1 flags=0x10000(runtime) hashes=1+1 location=embedded"
        echo "Timestamp=1 Jan 2099 at 00:00:00"
        echo "TeamIdentifier=$SIGN_STUB_TEAM"
    } >&2
    ;;
*) exit 1 ;;
esac
EOF
# sign.sh compares a profile's end with today, which it asks date(1) for;
# the stand-in answers that one question with a fixed day, so that no case
# reads the clock, and fails on any other.
cat >"$stubs/date" <<'EOF'
#!/bin/bash
# check-bundle-test.sh's stand-in for date(1): reads no clock.
[[ $# -eq 2 && $1 == -u && $2 == +%Y-%m-%dT%H:%M:%SZ ]] || exit 1
echo 2026-01-01T00:00:00Z
EOF
chmod +x "$stubs/security" "$stubs/codesign" "$stubs/date"

# A guard on the guard: the stand-ins are what sign.sh will find.
for program in security codesign date; do
    [[ $(PATH="$stubs:$PATH" command -v "$program") == "$stubs/$program" ]] || {
        echo "FAIL the stand-in for $program is not first on PATH; no sign.sh case is run"
        exit 1
    }
done

# fixture_profile <file> <bundle id> [entitlement]: a decoded profile for
# <team>.<bundle id> that lists the fixture certificate and grants
# [entitlement]; it ends at $profile_end (2099-01-01T00:00:00Z when unset).
fixture_profile() {
    plutil -create xml1 "$1"
    plutil -insert Entitlements -dictionary "$1"
    plutil -insert Entitlements.com\\.apple\\.application-identifier -string "$fixture_team.$2" "$1"
    [[ $# -lt 3 ]] || plutil -insert "Entitlements.${3//./\\.}" -bool YES "$1"
    plutil -insert ExpirationDate -date "${profile_end:-2099-01-01T00:00:00Z}" "$1"
    plutil -insert DeveloperCertificates -array "$1"
    plutil -insert DeveloperCertificates.0 -data "$(base64 <"$tmp/fixture-certificate.der")" "$1"
}
fixture_profile "$tmp/app.provisionprofile" me.netwalk.garim com.apple.developer.system-extension.install
fixture_profile "$tmp/extension.provisionprofile" "$extension_name"

# The tool bundle of scripts/build.sh, reduced to what sign.sh reads: an
# executable, the plist, the extension with its Mach service name.
tool=$tmp/tool/Garim.app
mkdir -p "$tool/Contents/MacOS" "$tool/Contents/Library/SystemExtensions"
cp "$host_plist" "$tool/Contents/Info.plist"
cp "$bin/main" "$tool/Contents/MacOS/Garim"
cp -R "$extension_src" "$tool/Contents/Library/SystemExtensions/"
tool_extension_plist=$tool/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist
plutil -insert CMIOExtension -dictionary "$tool_extension_plist"
plutil -insert CMIOExtension.CMIOExtensionMachServiceName -string fixture "$tool_extension_plist"

# A keychain file for --keychain; the stand-ins never open it.
keychain=$tmp/signing.keychain-db
printf 'fixture keychain\n' >"$keychain"

# run_sign <case> [arguments...]: sign.sh with the stand-ins first on PATH,
# run in $SIGN_RUN_IN when that is set;
# $out is its output, $transcript what the stand-ins were asked, with the
# keychain, the temporary paths and the made-up identity replaced by names.
run_sign() {
    local log=$tmp/stub-logs/$1
    shift
    mkdir -p "$tmp/stub-logs"
    : >"$log"
    status=0
    out=$(cd "${SIGN_RUN_IN:-.}" && PATH="$stubs:$PATH" TMPDIR=$tmp/signtmp SIGN_STUB_LOG=$log SIGN_STUB_STATE=$tmp/stub-state \
        SIGN_STUB_TEAM=$fixture_team SIGN_STUB_IDENTITY=$fixture_identity SIGN_STUB_BREAK=${SIGN_STUB_BREAK:-} \
        SIGN_STUB_INVALID=${SIGN_STUB_INVALID:-} "$scripts/sign.sh" "$@" 2>&1) || status=$?
    transcript=$(sed -e "s#$keychain#<KEYCHAIN>#g" -e "s#$tmp#<TMP>#g" -e 's#garim-sign\.[A-Za-z0-9]*#garim-sign.<RANDOM>#g' \
        -e "s#$fixture_identity#<IDENTITY>#g" "$log")
}

# copy_bundle <case> <bundle>: a copy of <bundle> at $app.
copy_bundle() {
    mkdir -p "$tmp/sign/$1"
    cp -R "$2" "$tmp/sign/$1/"
    app=$tmp/sign/$1/Garim.app
}

# after_run <bundle>: adds to $transcript what sign.sh wrote into the
# bundle that the stand-ins do not see: the extension's Mach service name.
after_run() {
    transcript+=$'\n'"after the run: CMIOExtensionMachServiceName=$(plutil -extract \
        CMIOExtension.CMIOExtensionMachServiceName raw -o - \
        "$1/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist" 2>&1)"
}

# matches_golden <golden file>: $transcript equals the file, else $status
# is 999 and $out the difference. With GARIM_RECORD_SIGN_GOLDEN=1 the file
# is written and the case fails, so a recording never passes; review the
# file's diff and run again without the variable. Refused under CI.
matches_golden() {
    if [[ ${GARIM_RECORD_SIGN_GOLDEN:-} == 1 ]]; then
        status=999
        if [[ -n ${CI:-} ]]; then
            out="GARIM_RECORD_SIGN_GOLDEN is refused under CI; nothing was recorded"
        else
            printf '%s\n' "$transcript" >"$1"
            out="recorded $1; review the diff and run again without the variable"
        fi
        return
    fi
    if ! diff -u "$1" <(printf '%s\n' "$transcript") >"$tmp/golden.diff"; then
        status=999
        out=$(cat "$tmp/golden.diff")
    fi
}

# ---- cases: sign.sh, the three-argument form (the tool bundle) ------------

# Every command the tool path runs, in order, with its arguments, as it ran
# before sign.sh learnt the host bundle.
copy_bundle the_tool_path_runs_the_same_commands "$tool"
run_sign tool-path "$app" "$tmp/app.provisionprofile" "$tmp/extension.provisionprofile"
after_run "$app"
matches_golden "$scripts/tests/sign-tool-commands.golden"
verdict the_tool_path_runs_the_same_commands 0 "signed: $app" '!com.apple.security.device.camera'

# Writing into an existing file keeps that file's attributes, so an embedded
# profile already in place, quarantined, must be replaced, not written over.
# The tool path, because with --host the check before signing refuses such
# a bundle first.
copy_bundle sign_sh_embeds_the_profiles_also_over_an_existing_embedded_profile "$tool"
existing=("$app/Contents/embedded.provisionprofile"
    "$app/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/embedded.provisionprofile")
for embedded in "${existing[@]}"; do
    echo 'an earlier profile' >"$embedded"
    xattr -w com.apple.quarantine '0081;00000000;Safari;' "$embedded"
done
run_sign over-existing "$app" "$tmp/app.provisionprofile" "$tmp/extension.provisionprofile"
for embedded in "${existing[@]}"; do
    names=$(xattr "$embedded" 2>&1) || status=999
    if grep -qxF com.apple.quarantine <<<"$names"; then
        status=999
        out+=$'\n'"$embedded carries: $names"
    fi
done
verdict sign_sh_embeds_the_profiles_also_over_an_existing_embedded_profile 0 "signed: $app"

copy_bundle the_three_argument_form_reaches_the_profiles "$tool"
run_sign none "$app" "$tmp/no-app-profile" "$tmp/no-extension-profile"
verdict the_three_argument_form_reaches_the_profiles 1 'no such profile' '!host bundle'

run_sign none "$tmp/no-such/Garim.app" "$tmp/app.provisionprofile" "$tmp/extension.provisionprofile"
verdict a_mistyped_bundle_without_the_host_option_is_not_a_garim_app 1 'not a Garim.app with the extension embedded'

# ---- cases: sign.sh, the arguments ----------------------------------------

# no_identity_was_read: the stand-ins were not asked anything (sets $status
# to 999 if they were).
no_identity_was_read() {
    [[ -z $transcript ]] || status=999
}

# first_line_is <text>: the output's first line is <text>.
first_line_is() {
    [[ $(head -n 1 <<<"$out") == "$1" ]] || status=999
}

host_line="sign.sh: the host bundle (app entitlements: HostApp/HostApp.entitlements)"
profiles=("$tmp/app.provisionprofile" "$tmp/extension.provisionprofile")
host_app=$tmp/HostBundle/Garim.app

run_sign none
no_identity_was_read
verdict no_arguments_is_usage 64 'usage:' '--host'

# The grammar: --host and --keychain <file> only before the bundle, each
# once, --minimum report only last and only with --host. Each row has real
# bundles and profiles, so only the order refuses.
grammar_case() {
    local name=$1
    shift
    run_sign none "$@"
    no_identity_was_read
    verdict "$name" 64 'usage:'
}
grammar_case the_host_option_alone_is_usage --host
grammar_case the_host_option_must_come_first "$tool" "${profiles[@]}" --host
grammar_case the_host_option_is_given_once --host --host "$host_app" "${profiles[@]}"
grammar_case the_minimum_option_needs_the_host_option "$tool" "${profiles[@]}" --minimum report
grammar_case the_minimum_option_is_accepted_only_last --host "$host_app" --minimum report "${profiles[@]}"
grammar_case the_minimum_option_needs_its_value --host "$host_app" "${profiles[@]}" --minimum
grammar_case the_minimum_option_takes_only_report --host "$host_app" "${profiles[@]}" --minimum x
grammar_case the_keychain_option_needs_its_value --keychain
grammar_case the_keychain_option_is_given_once --keychain "$keychain" --keychain "$keychain" "$tool" "${profiles[@]}"
grammar_case the_keychain_option_after_the_bundle_is_usage "$tool" --keychain "$keychain" x
grammar_case the_keychain_option_last_is_usage --host "$host_app" "${profiles[@]}" --keychain
grammar_case the_keychain_option_in_place_of_a_profile_is_usage "$tool" --keychain "$keychain"
grammar_case the_keychain_option_leaves_three_arguments --host --keychain "$keychain" "$host_app"
grammar_case the_not_before_option_needs_the_host_option \
    --extension-profile-not-before 2099-01-01 "$tool" "${profiles[@]}"
grammar_case the_not_before_option_is_given_once --host --extension-profile-not-before 2099-01-01 \
    --extension-profile-not-before 2099-01-01 "$host_app" "${profiles[@]}"
for bad in 2099-1-01 20990101 2099-01-01T00:00:00Z ''; do
    grammar_case "the_not_before_option_takes_a_date_of_its_shape ('$bad')" --host \
        --extension-profile-not-before "$bad" "$host_app" "${profiles[@]}"
done
grammar_case the_not_before_option_needs_its_value --host --extension-profile-not-before
grammar_case "the_not_before_option_needs_its_value (the bundle taken as the value)" --host \
    --extension-profile-not-before "$host_app" "${profiles[@]}"
grammar_case the_not_before_option_after_the_bundle_is_usage --host "$host_app" "${profiles[@]}" \
    --extension-profile-not-before 2099-01-01

# The keychain is used as given, so it must name a regular file by an
# absolute path; refused before the bundle is looked at.
for given in "$tmp/no-such.keychain-db" "$tmp"; do
    run_sign none --host --keychain "$given" "$host_app" "${profiles[@]}"
    no_identity_was_read
    verdict "a_keychain_that_is_no_file_is_refused ($given)" 64 "sign.sh: --keychain: not a regular file: $given" \
        "!$host_line"
done
# Refused as relative even where a regular file of that name lies in the
# directory sign.sh runs in.
mkdir "$tmp/relative-keychain"
printf 'fixture keychain\n' >"$tmp/relative-keychain/signing.keychain-db"
SIGN_RUN_IN=$tmp/relative-keychain run_sign none --host --keychain signing.keychain-db "$host_app" "${profiles[@]}"
no_identity_was_read
verdict a_relative_keychain_is_refused 64 'sign.sh: --keychain: not an absolute path: signing.keychain-db' "!$host_line"

# ---- cases: sign.sh, which bundle (a guard before any identity) -----------

# Without --host, a bundle that holds the runtime library or the models is
# refused, also when assembled only half-way or when the place is a
# dangling link.
run_sign none "$good" "$tmp/no-app-profile" "$tmp/no-extension-profile"
no_identity_was_read
verdict sign_refuses_the_host_bundle 64 'host bundle' 'pass --host'

mkdir -p "$tmp/half/Garim.app/Contents/Resources/models"
run_sign none "$tmp/half/Garim.app" "$tmp/no-app-profile" "$tmp/no-extension-profile"
no_identity_was_read
verdict sign_refuses_a_half_assembled_host_bundle 64 'host bundle' 'pass --host'

copy_bundle a_dangling_library_link_counts_as_the_host_bundle "$tool"
mkdir -p "$app/Contents/Frameworks"
ln -s nowhere "$app/Contents/Frameworks/libonnxruntime.dylib"
run_sign none "$app" "${profiles[@]}"
no_identity_was_read
verdict a_dangling_library_link_counts_as_the_host_bundle 64 'host bundle' 'pass --host'

# With --host, a bundle that holds neither is refused.
run_sign none --host "$tool" "${profiles[@]}"
no_identity_was_read
verdict the_host_option_refuses_the_tool_bundle 64 'not the host bundle'

run_sign none --host "$tmp/no-such/Garim.app" "${profiles[@]}"
no_identity_was_read
verdict a_mistyped_bundle_with_the_host_option_is_not_the_host_bundle 64 'not the host bundle'

# ---- cases: sign.sh --host, the check before signing ----------------------

# The bundle assembled from the repository's model by bundle-host.sh above,
# so the check passes against the repository's manifest, which is the one
# sign.sh reads. Without it this case fails and the run stops at the next
# copy (set -e), with a non-zero status.
[[ -d $host_app ]] || {
    echo "FAIL no assembled host bundle at $host_app; the sign.sh --host cases cannot run"
    failures=$((failures + 1))
}
rule_ids=(layout agent runtime-once model-once plist usage arch minimum minimum-unreadable dependencies not-the-tool version licences developer-team attributes not-running)
no_rule_fails=()
for rule in "${rule_ids[@]}"; do no_rule_fails+=("!check-bundle: $rule:"); done

copy_bundle with_the_host_option_the_script_stops_at_a_missing_profile_before_any_identity "$host_app"
run_sign none --host "$app" "$tmp/no-app-profile" "$tmp/no-extension-profile"
no_identity_was_read
first_line_is "$host_line"
verdict with_the_host_option_the_script_stops_at_a_missing_profile_before_any_identity 1 \
    'no such profile' "${no_rule_fails[@]}" '!nothing was signed'

run_sign none --host "$tmp/half/Garim.app" "${profiles[@]}"
no_identity_was_read
first_line_is "$host_line"
verdict with_the_host_option_a_half_assembled_bundle_fails_the_check 1 \
    'check-bundle: layout:' 'nothing was signed'

# The runtime library built for macOS 14.0, above the fixture plist's 13.0.
copy_bundle a_host_bundle_that_fails_its_check_is_not_signed "$host_app"
cp "$bin/runtime-14" "$app/Contents/Frameworks/libonnxruntime.dylib"
run_sign none --host "$app" "${profiles[@]}"
no_identity_was_read
first_line_is "$host_line"
verdict a_host_bundle_that_fails_its_check_is_not_signed 1 'check-bundle: minimum:' 'nothing was signed'

run_sign none --host "$app" "$tmp/no-app-profile" "$tmp/no-extension-profile" --minimum report
no_identity_was_read
first_line_is "$host_line"
verdict the_minimum_option_lets_it_reach_the_profiles 1 'check-bundle: minimum (reported):' \
    'sign.sh: --minimum report: the bundle'"'"'s minimum macOS is reported, not enforced; do not give this bundle to anyone' \
    'no such profile' '!check-bundle: minimum:' '!nothing was signed'

# sign.sh's check compares the extension's text with the repository's
# fluent file, so a bundle that kept the development sentence is refused.
copy_bundle sign_host_refuses_a_bundle_whose_extension_kept_the_literal "$host_app"
plutil -replace NSSystemExtensionUsageDescription -string "$extension_literal" \
    "$app/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist"
run_sign none --host "$app" "${profiles[@]}"
no_identity_was_read
first_line_is "$host_line"
verdict sign_host_refuses_a_bundle_whose_extension_kept_the_literal 1 \
    "$extension_unlike" 'nothing was signed'

# sign.sh's check compares the extension's picture with the repository's
# file, so a bundle carrying another picture (well formed) is refused.
copy_bundle sign_host_refuses_a_bundle_whose_picture_is_not_the_repositorys "$host_app"
png_header 1280 720 8 2 >"$app/$picture_place"
run_sign none --host "$app" "${profiles[@]}"
no_identity_was_read
first_line_is "$host_line"
verdict sign_host_refuses_a_bundle_whose_picture_is_not_the_repositorys 1 \
    "check-bundle: not-running: $picture_place is not the file --not-running names" 'nothing was signed'

# ---- cases: sign.sh --host, run to its end with the stand-ins -------------

# host_copy <case>: a copy of the assembled host bundle at $app, its
# extension given the Mach service name key the built extension carries.
host_copy() {
    copy_bundle "$1" "$host_app"
    local plist=$app/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/Info.plist
    plutil -insert CMIOExtension -dictionary "$plist"
    plutil -insert CMIOExtension.CMIOExtensionMachServiceName -string fixture "$plist"
}

# What the host path runs: the library first and without entitlements,
# then the extension and the app; no --deep when signing. The commands,
# not their effect: no identity signs anything here.
host_copy the_host_path_runs_the_designed_commands
run_sign host-path --host "$app" "${profiles[@]}"
after_run "$app"
matches_golden "$scripts/tests/sign-host-commands.golden"
first_line_is "$host_line"
verdict the_host_path_runs_the_designed_commands 0 "signed: $app" com.apple.security.device.camera \
    "${no_rule_fails[@]}"

# host_keychain_case <case> <words before the bundle...>: the host path with
# a keychain runs the commands of sign-host-commands.golden, with the
# keychain after find-identity's arguments and after --sign <IDENTITY> in
# the three signing lines, and nothing else changed.
host_keychain_case() {
    local name=$1 expected
    shift
    host_copy "$name"
    run_sign "$name" "$@" "$app" "${profiles[@]}"
    after_run "$app"
    expected=$(sed -e "s#/the_host_path_runs_the_designed_commands/#/$name/#g" \
        -e 's#^security find-identity -v -p codesigning$#& <KEYCHAIN>#' \
        -e 's# --sign <IDENTITY> # --sign <IDENTITY> --keychain <KEYCHAIN> #' \
        "$scripts/tests/sign-host-commands.golden")
    [[ $(grep -c '<KEYCHAIN>' <<<"$expected") -eq 4 ]] || { status=999; out="the golden file no longer has the four lines"; }
    if ! diff -u <(printf '%s\n' "$expected") <(printf '%s\n' "$transcript") >"$tmp/golden.diff"; then
        status=999
        out=$(cat "$tmp/golden.diff")
    fi
    first_line_is "$host_line"
    verdict "$name" 0 "signed: $app" "${no_rule_fails[@]}"
}
host_keychain_case the_host_path_with_a_keychain_runs_the_designed_commands --host --keychain "$keychain"
host_keychain_case the_keychain_option_may_come_before_the_host_option --keychain "$keychain" --host

# --extension-profile-not-before: the extension's profile may not end before
# the date the VERSION file records; the app's profile is not held to it.
host_copy the_not_before_option_beside_minimum_report_is_accepted
run_sign not-before-minimum --host --extension-profile-not-before 2099-01-01 "$app" "${profiles[@]}" \
    --minimum report
verdict the_not_before_option_beside_minimum_report_is_accepted 0 "signed: $app"

host_copy an_extension_profile_ending_before_the_date_is_refused
run_sign not-before-later --host --extension-profile-not-before 2099-01-02 "$app" "${profiles[@]}"
! grep -q "^codesign " <<<"$transcript" || status=999
verdict an_extension_profile_ending_before_the_date_is_refused 1 \
    "sign.sh: $tmp/extension.provisionprofile ends on 2099-01-01T00:00:00Z, before the recorded 2099-01-02: the VERSION file's profile-expires is later than this profile's end" \
    '!signed: '

host_copy an_extension_profile_ending_on_the_date_passes
run_sign not-before-on --host --extension-profile-not-before 2099-01-01 "$app" "${profiles[@]}"
verdict an_extension_profile_ending_on_the_date_passes 0 "signed: $app" \
    'profile for <TEAM>.me.netwalk.garim.camera-extension valid until 2099-01-01T00:00:00Z'

host_copy an_app_profile_ending_before_the_date_passes
profile_end=2098-06-01T00:00:00Z fixture_profile "$tmp/early-app.provisionprofile" me.netwalk.garim \
    com.apple.developer.system-extension.install
run_sign not-before-app --host --extension-profile-not-before 2099-01-01 "$app" \
    "$tmp/early-app.provisionprofile" "$tmp/extension.provisionprofile"
verdict an_app_profile_ending_before_the_date_passes 0 "signed: $app"

host_copy an_extension_profile_whose_expiration_is_not_a_date_is_refused
cp "$tmp/extension.provisionprofile" "$tmp/garbage-extension.provisionprofile"
plutil -replace ExpirationDate -string garbage "$tmp/garbage-extension.provisionprofile"
run_sign not-before-garbage --host --extension-profile-not-before 2099-01-01 "$app" \
    "$tmp/app.provisionprofile" "$tmp/garbage-extension.provisionprofile"
! grep -q "^codesign " <<<"$transcript" || status=999
verdict an_extension_profile_whose_expiration_is_not_a_date_is_refused 1 \
    "sign.sh: $tmp/garbage-extension.provisionprofile has an expiration date of another form" '!signed: '

# The identity is present but not valid (an incomplete chain, or expired):
# named so, without the listing; the second look takes the keychain too.
copy_bundle an_identity_that_is_not_valid_is_named_so "$tool"
SIGN_STUB_INVALID=listed run_sign invalid --keychain "$keychain" "$app" "${profiles[@]}"
[[ $transcript == *"security find-identity -p codesigning <KEYCHAIN>"* ]] || status=999
verdict an_identity_that_is_not_valid_is_named_so 1 \
    'found a Developer ID Application identity that is not valid: its certificate chain is incomplete (the Developer ID intermediate certificate is missing) or it has expired' \
    '!Example Name' '!ABCDE12345' "!$fixture_identity" '!expected one'

copy_bundle no_identity_at_all_keeps_its_sentence "$tool"
SIGN_STUB_INVALID=none run_sign no-identity "$app" "${profiles[@]}"
grep -qx 'security find-identity -p codesigning' <<<"$transcript" || status=999
verdict no_identity_at_all_keeps_its_sentence 1 \
    'expected one Developer ID Application identity in the keychain, found 0' '!not valid'

# The check runs again on the signed bundle: the stand-in for codesign puts
# a second file into Contents/MacOS when it "signs" the app.
host_copy a_signed_bundle_that_fails_its_check_is_reported
SIGN_STUB_BREAK=1 run_sign broken --host "$app" "${profiles[@]}"
verdict a_signed_bundle_that_fails_its_check_is_reported 1 'check-bundle: layout:' \
    'sign.sh: the signed bundle fails its check; assemble the bundle again before signing' '!signed: '

# A profile downloaded with a browser carries a quarantine attribute and the
# address it came from; neither may reach the bundle. Copies of the fixture
# profiles carry them, so that no other case sees the attributes.
host_copy sign_sh_embeds_the_profiles_without_their_extended_attributes
mkdir -p "$tmp/attributed"
attributed=("$tmp/attributed/app.provisionprofile" "$tmp/attributed/extension.provisionprofile")
cp "${profiles[0]}" "${attributed[0]}"
cp "${profiles[1]}" "${attributed[1]}"
given_attributes=(com.apple.quarantine com.apple.metadata:kMDItemWhereFroms com.example.x)
for profile in "${attributed[@]}"; do
    xattr -w com.apple.quarantine '0081;00000000;Safari;' "$profile"
    xattr -w com.apple.metadata:kMDItemWhereFroms fixture "$profile"
    xattr -w com.example.x fixture "$profile"
done
run_sign attributed --host "$app" "${attributed[@]}"
for embedded in "$app/Contents/embedded.provisionprofile" \
    "$app/Contents/Library/SystemExtensions/$extension_name.systemextension/Contents/embedded.provisionprofile"; do
    names=$(xattr "$embedded" 2>&1) || status=999
    if grep -qxF -e "${given_attributes[0]}" -e "${given_attributes[1]}" -e "${given_attributes[2]}" <<<"$names"; then
        status=999
        out+=$'\n'"$embedded carries: $names"
    fi
done
# The profiles sign.sh was given are read, never changed.
for profile in "${attributed[@]}"; do
    names=$(xattr "$profile" 2>&1) || status=999
    for attribute in "${given_attributes[@]}"; do
        grep -qxF "$attribute" <<<"$names" || { status=999; out+=$'\n'"$profile lost $attribute"; }
    done
done
verdict sign_sh_embeds_the_profiles_without_their_extended_attributes 0 "signed: $app"

# ---- cases: the host's entitlements ---------------------------------------

# The tool's two keys and their values, and the camera; nothing else (no
# JIT, unsigned memory or library validation key).
host_entitlements=$scripts/../HostApp/HostApp.entitlements
status=0
out=$(plutil -lint "$host_entitlements" 2>&1) || status=$?
# shellcheck disable=SC2016 # the placeholder $(TeamIdentifierPrefix) is meant literally
expected_host_entitlements='{"com.apple.developer.system-extension.install":true,"com.apple.security.application-groups":["$(TeamIdentifierPrefix)me.netwalk.garim"],"com.apple.security.device.camera":true}'
[[ $(plutil -convert json -o - "$host_entitlements" 2>/dev/null) == "$expected_host_entitlements" ]] || status=999
[[ $(plutil -remove com\\.apple\\.security\\.device\\.camera -o - "$host_entitlements" 2>/dev/null | plutil -convert json -o - - 2>/dev/null) == \
    "$(plutil -convert json -o - "$scripts/../ContainerApp/ContainerApp.entitlements" 2>/dev/null)" ]] || status=999
verdict the_host_entitlements_are_the_tools_plus_the_camera 0

# ---- cases: Apple's inside-out rule, with ad-hoc signatures ---------------
#
# These cases run codesign itself (ad hoc, no timestamp, no identity) and
# not sign.sh. They prove that signing the library, the extension and then
# the app gives a seal that verifies, and that the check accepts a signed
# layout (the profiles and _CodeSignature directories). They do not prove
# sign.sh's order, a Developer ID signature, the profiles, notarisation or
# library validation by team.

# ad_hoc <path>: an ad-hoc signature with the hardened runtime.
ad_hoc() {
    codesign --force --options runtime -s - "$1" 2>&1
}

fresh an_inside_out_ad_hoc_signature_verifies_and_passes_the_check
echo 'fixture profile' >"$app/Contents/embedded.provisionprofile"
echo 'fixture profile' >"$ext/Contents/embedded.provisionprofile"
status=0
out=$(ad_hoc "$app/Contents/Frameworks/libonnxruntime.dylib" && ad_hoc "$ext" && ad_hoc "$app" &&
    codesign --verify --strict --deep --verbose=2 "$app" 2>&1) || status=$?
if [[ $status -eq 0 ]]; then
    run_check
fi
verdict an_inside_out_ad_hoc_signature_verifies_and_passes_the_check 0 "${no_rule_fails[@]}"

# The linker's own signature on the fixture library does not carry the
# runtime flag, so signing it again changes its code hash and breaks the
# app's seal over it.
fresh signing_the_library_last_breaks_the_seal
echo 'fixture profile' >"$app/Contents/embedded.provisionprofile"
echo 'fixture profile' >"$ext/Contents/embedded.provisionprofile"
status=0
out=$(ad_hoc "$ext" && ad_hoc "$app" && ad_hoc "$app/Contents/Frameworks/libonnxruntime.dylib" &&
    codesign --verify --strict --deep --verbose=2 "$app" 2>&1) || status=$?
verdict signing_the_library_last_breaks_the_seal 1 'nested code is modified or invalid' \
    'file modified:' 'Contents/Frameworks/libonnxruntime.dylib'

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
