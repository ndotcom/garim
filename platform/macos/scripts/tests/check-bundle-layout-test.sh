#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for check-bundle.sh (ADR-0019's Confirmation for the host bundle):
# the bundle's layout, its models and identifiers, its usage texts and
# localisations, and its slices' architectures and minimum versions.
# The good bundle and the case runner are check-bundle-fixture.sh's.
#
# usage: scripts/tests/check-bundle-layout-test.sh     (macOS with the command-line tools)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

# shellcheck disable=SC2034,SC2154 # the fixture sets the values these cases read and reads out and status, which they set
set -euo pipefail
# shellcheck source=check-bundle-fixture.sh disable=SC1091
. "$(dirname "$0")/check-bundle-fixture.sh"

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

summary
