#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for check-bundle.sh (ADR-0019's Confirmation for the host bundle):
# dependencies, licence files, the launch agent, run paths and the rest of
# the layout; the versions, the extension's own version and the developer team.
# The good bundle and the case runner are check-bundle-fixture.sh's.
#
# usage: scripts/tests/check-bundle-identity-test.sh     (macOS with the command-line tools)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

# shellcheck disable=SC2034,SC2154 # the fixture sets the values these cases read and reads out and status, which they set
set -euo pipefail
# shellcheck source=check-bundle-fixture.sh disable=SC1091
. "$(dirname "$0")/check-bundle-fixture.sh"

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

summary
