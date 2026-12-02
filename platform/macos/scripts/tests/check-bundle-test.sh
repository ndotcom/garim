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
licences=(LICENSE THIRD_PARTY.md models/yunet/LICENSE
    assets/fonts/pretendard/OFL.txt assets/covers/emoji/LICENSE
    assets/covers/emoji/LICENSE-2.0.txt
    onnxruntime/LICENSE onnxruntime/ThirdPartyNotices.txt)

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
exe "$bin/main-x86-10.13" x86_64 10.13
exe "$bin/main-x86-15" x86_64 15.0
lipo -create "$bin/main" "$bin/main-x86-10.13" -output "$bin/main-fat-old"
lipo -create "$bin/main" "$bin/main-x86-15" -output "$bin/main-fat-high"
exe "$bin/main-swift" arm64 13.0 -L"$(xcrun --show-sdk-path)/usr/lib/swift" -lswiftCore
exe "$bin/main-foreign-rpath" arm64 13.0 -Wl,-rpath,/opt/fixture/lib
xcrun vtool -set-build-version macos 15.0 15.0 -replace -output "$bin/ext-15" "$bin/main" 2>/dev/null

dylib "$bin/runtime" @rpath/libonnxruntime.1.dylib 13.0
dylib "$bin/runtime-14" @rpath/libonnxruntime.1.dylib 14.0
xcrun vtool -remove-build-version macos -output "$bin/runtime-unreadable" "$bin/runtime" 2>/dev/null
dylib "$bin/runtime-x86" @rpath/libonnxruntime.1.dylib 13.0 -arch x86_64
dylib "$bin/libfixture.dylib" /usr/local/lib/libfixture.dylib 13.0
dylib "$bin/libextra.dylib" @rpath/libextra.dylib 13.0
dylib "$bin/runtime-foreign" @rpath/libonnxruntime.1.dylib 13.0 "$bin/libfixture.dylib"
exe "$bin/main-foreign" arm64 13.0 "$bin/libfixture.dylib"
exe "$bin/main-rpath" arm64 13.0 "$bin/libextra.dylib" -Wl,-rpath,@executable_path/../Frameworks

printf 'not a model: a fixture for check-bundle-test.sh\n' >"$bin/$model_name"
model_hash=$(shasum -a 256 "$bin/$model_name" | cut -d' ' -f1)

# The commented entry ahead of the real one must not be read.
manifest=$tmp/MANIFEST.toml
cat >"$manifest" <<EOF
# [[model]]
# name     = "yunet"
# file     = "commented.onnx"
# sha256   = "0000000000000000000000000000000000000000000000000000000000000000"

[[model]]
name    = "yunet"
license = "MIT"
file    = "$model_name"
sha256  = "$model_hash"
EOF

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
host_plist=$tmp/parts/Info.plist
write_plist "$host_plist" me.netwalk.garim Garim 1
runtime_dir=$tmp/parts/runtime
mkdir -p "$runtime_dir"
cp "$bin/runtime" "$runtime_dir/libonnxruntime.dylib"
echo 'fixture licence' >"$runtime_dir/LICENSE"
echo 'fixture notices' >"$runtime_dir/ThirdPartyNotices.txt"

good=$tmp/good/Garim.app
mkdir -p "$good/Contents/MacOS" "$good/Contents/Frameworks" \
    "$good/Contents/Resources/models/yunet" "$good/Contents/Library/SystemExtensions"
cp "$host_plist" "$good/Contents/Info.plist"
cp "$bin/main" "$good/Contents/MacOS/Garim"
cp "$bin/runtime" "$good/Contents/Frameworks/libonnxruntime.dylib"
cp "$bin/$model_name" "$good/Contents/Resources/models/yunet/$model_name"
for f in "${licences[@]}"; do
    mkdir -p "$(dirname "$good/Contents/Resources/licenses/$f")"
    echo "fixture stand-in for $f" >"$good/Contents/Resources/licenses/$f"
done
cp -R "$extension_src" "$good/Contents/Library/SystemExtensions/"

# ---- the case runner ------------------------------------------------------

# fresh <case>: a copy of the good bundle at $app; $ext is its extension.
fresh() {
    mkdir -p "$tmp/cases/$1"
    cp -R "$good" "$tmp/cases/$1/"
    app=$tmp/cases/$1/Garim.app
    ext=$app/Contents/Library/SystemExtensions/$extension_name.systemextension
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
verdict the_good_bundle_passes 0 '!check-bundle: layout:' '!check-bundle: model-once:'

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

fresh a_usage_description_fails
plutil -insert NSCameraUsageDescription -string x "$app/Contents/Info.plist"
run_check
verdict a_usage_description_fails 1 'check-bundle: plist:'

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
chmod 000 "$app/Contents/Resources/licenses/LICENSE"
run_check
chmod 644 "$app/Contents/Resources/licenses/LICENSE"
verdict an_unreadable_file_is_a_violation_and_the_rest_runs 1 'check-bundle: layout:' \
    'check-bundle: note: licence files'

fresh an_unparseable_extension_plist_is_a_violation_and_the_rest_runs
echo 'not a plist' >"$ext/Contents/Info.plist"
run_check
verdict an_unparseable_extension_plist_is_a_violation_and_the_rest_runs 1 'check-bundle: plist:' \
    'check-bundle: note: licence files'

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

# ---- cases: bundle-host.sh, with the real repository's model and licences --

bundle=$scripts/bundle-host.sh
repository=$(cd "$scripts/../../.." && pwd)

# run_bundle [arguments...]
run_bundle() {
    status=0
    out=$("$bundle" "$@" 2>&1) || status=$?
}

run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --out "$tmp/HostBundle"
if [[ $status -eq 0 ]]; then
    app=$tmp/HostBundle/Garim.app
    status=0
    out=$("$check" "$app" --manifest "$repository/models/MANIFEST.toml" 2>&1) || status=$?
fi
verdict the_assembled_fixture_passes_the_check 0

run_bundle --host "" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --out "$tmp/HostBundle"
verdict an_empty_argument_is_refused 64 '--host'

run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --out "$tmp/Elsewhere"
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
    --plist "$host_plist" --out "$tmp/linked-out/HostBundle"
[[ -f $tmp/victim/Garim.app/marker ]] || status=999
verdict a_host_bundle_symlink_is_refused 64

mkdir -p "$tmp/victim2/Garim.app" "$tmp/linked-app/HostBundle"
: >"$tmp/victim2/Garim.app/marker"
ln -s "$tmp/victim2/Garim.app" "$tmp/linked-app/HostBundle/Garim.app"
run_bundle --host "$bin/main" --runtime-dir "$runtime_dir" --extension "$extension_src" \
    --plist "$host_plist" --out "$tmp/linked-app/HostBundle"
[[ -f $tmp/victim2/Garim.app/marker && -L $tmp/linked-app/HostBundle/Garim.app ]] || status=999
verdict a_linked_garim_app_is_refused 64

# ---- cases: sign.sh refuses the host bundle before it looks up an identity --

status=0
out=$("$scripts/sign.sh" "$good" "$tmp/no-app-profile" "$tmp/no-extension-profile" 2>&1) || status=$?
verdict sign_refuses_the_host_bundle 64 'host bundle'

# Half-assembled: the model is in, the runtime library not yet.
mkdir -p "$tmp/half/Garim.app/Contents/Resources/models"
status=0
out=$("$scripts/sign.sh" "$tmp/half/Garim.app" "$tmp/no-app-profile" "$tmp/no-extension-profile" 2>&1) || status=$?
verdict sign_refuses_a_half_assembled_host_bundle 64 'host bundle'

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
