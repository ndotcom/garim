#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# The camera extension's own version (CameraExtension/VERSION, ADR-0019's
# amendment of 2026-12-16) rises whenever what is built into the extension
# changes. Two checks on the tree:
#   - the digest scripts/extension-inputs.sh computes equals the file's
#     `inputs`, so a change to an input cannot go unnoticed;
#   - against a base revision (GARIM_EXTENSION_BASE, a git revision, the
#     pull request's base in CI), so that `inputs` cannot simply be
#     refreshed: changed inputs with the same version fail, and so does a
#     lowered version, and so does a changed profile-expires with the same
#     version (the date is that of the profile the version was first
#     released with). A base without the file passes (the first version);
#     a base of the older form, two lines without the date, is read with
#     extension-version.sh --base and the date's rule passes it.
#     Without a base, or with one that cannot be read, CI=true fails and
#     anywhere else the base cases are skipped with one line saying so.
#
# Runs its self-test cases on fixture trees it writes into a temporary
# directory (the base cases in a git repository made there, with an
# identity given on the command line), then the real check on this
# repository. Needs bash 3.2 or later, git and shasum or sha256sum; runs on
# macOS and Linux.
#
# usage: scripts/tests/extension-version-test.sh
#        GARIM_EXTENSION_BASE=<revision> scripts/tests/extension-version-test.sh
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

# shellcheck disable=SC2016 # the cases' changes are shell text, run by eval
set -euo pipefail

macos=$(cd "$(dirname "$0")/../.." && pwd)
repository=$(cd "$macos/../.." && pwd)
inputs_script=$macos/scripts/extension-inputs.sh
reader=$macos/scripts/extension-version.sh
version_path=platform/macos/CameraExtension/VERSION
tmp=$(mktemp -d "${TMPDIR:-/tmp}/extension-version-test.XXXXXX")
# git writes its objects read-only; chmod first so that rm -r does not ask.
cleanup() {
    local final=$?
    chmod -R u+rwX "$tmp" || true
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0

# lines_of <file>: the file's lines, each with one trailing CR stripped; a
# last line without a newline is kept.
lines_of() {
    local line
    while IFS= read -r line || [[ -n $line ]]; do
        printf '%s\n' "${line%$'\r'}"
    done <"$1"
}

# version_order <a> <b>: prints -1, 0 or 1 as x.y.z <a> is below, equal to
# or above <b>, field by field as numbers.
version_order() {
    local a b i
    IFS=. read -r -a a <<<"$1"
    IFS=. read -r -a b <<<"$2"
    for i in 0 1 2; do
        if ((10#${a[i]} < 10#${b[i]})); then echo -1; return; fi
        if ((10#${a[i]} > 10#${b[i]})); then echo 1; return; fi
    done
    echo 0
}

# check_digest <root>: the tree's digest against the VERSION file's inputs.
check_digest() {
    local digest want
    digest=$("$inputs_script" "$1") || return 1
    want=$("$reader" --inputs "$1/$version_path") || return 1
    if [[ $digest != "$want" ]]; then
        echo "the extension's inputs changed: raise \`version\` in $version_path and set \`inputs\` to $digest"
        return 1
    fi
}

# check_base <root> <base revision, or empty> <ci 0|1>: the VERSION file
# against the one at the base revision.
check_base() {
    local root=$1 base=$2 ci=$3 version inputs expires base_version base_inputs base_expires
    local base_file=$tmp/base-VERSION
    version=$("$reader" "$root/$version_path") || return 1
    inputs=$("$reader" --inputs "$root/$version_path") || return 1
    expires=$("$reader" --profile-expires "$root/$version_path") || return 1
    if [[ -z $base ]]; then
        if ((ci)); then
            echo "no base to compare the extension's version with (set GARIM_EXTENSION_BASE)"
            return 1
        fi
        echo "skipped: no base to compare the extension's version with (GARIM_EXTENSION_BASE is not set)"
        return 0
    fi
    if ! "${git_command[@]}" -C "$root" rev-parse -q --verify "$base^{commit}" >/dev/null 2>&1; then
        if ((ci)); then
            echo "the base revision '$base' (GARIM_EXTENSION_BASE) cannot be read"
            return 1
        fi
        echo "skipped: the base revision '$base' (GARIM_EXTENSION_BASE) cannot be read"
        return 0
    fi
    if ! "${git_command[@]}" -C "$root" cat-file -e "$base:$version_path" 2>/dev/null; then
        echo "the base has no $version_path: nothing to compare with"
        return 0
    fi
    "${git_command[@]}" -C "$root" show "$base:$version_path" >"$base_file" || return 1
    if ! base_version=$("$reader" --base "$base_file" 2>&1); then
        echo "the VERSION file at the base ($base) is not usable: ${base_version#"extension-version: $base_file: "}"
        return 1
    fi
    base_inputs=$("$reader" --base --inputs "$base_file") || return 1
    base_expires=$("$reader" --base --profile-expires "$base_file") || return 1
    if [[ $inputs != "$base_inputs" && $version == "$base_version" ]]; then
        echo "inputs changed and the version did not: raise \`version\` in $version_path above $base_version"
        return 1
    fi
    if [[ -n $base_expires && $expires != "$base_expires" && $version == "$base_version" ]]; then
        echo "profile-expires changed and the version did not: it is the end of the profile $base_version was first released with; raise \`version\` in $version_path to change it"
        return 1
    fi
    if [[ $(version_order "$version" "$base_version") == -1 ]]; then
        echo "the version was lowered: $version is below the base's $base_version"
        return 1
    fi
    echo "the version $version against the base's $base_version: fine"
}

# verdict <name> <wanted status> [pattern...]: as extension-sources-test.sh's;
# a pattern starting with "!" must not appear in the output.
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

# run <command...>: $status and $out (stdout and stderr).
run() {
    status=0
    out=$("$@" 2>&1) || status=$?
}

# ---- fixtures -------------------------------------------------------------

# fresh <name>: a small repository tree in $tmp/<name> holding every input
# extension-inputs.sh reads, its path in $root.
fresh() {
    root=$tmp/$1
    local m=$root/platform/macos
    mkdir -p "$m/CameraExtension" "$m/scripts" "$root/i18n/en" "$root/assets/not-running"
    cat >"$m/CMakeLists.txt" <<'EOF'
cmake_minimum_required(VERSION 3.28)
project(GarimCamera LANGUAGES Swift)
include(Config/Version.cmake)
# extension-inputs: begin
set(GARIM_EXTENSION_ID me.example.extension)
add_library(TestPicture STATIC
  CameraExtension/Library.swift
  CameraExtension/Shared.swift)

add_executable(CameraExtension
  CameraExtension/main.swift
  CameraExtension/Stream.swift)
target_link_libraries(CameraExtension PRIVATE TestPicture)
set_target_properties(CameraExtension PROPERTIES
  OUTPUT_NAME ${GARIM_EXTENSION_ID})
# extension-inputs: end

add_executable(Garim MACOSX_BUNDLE
  ContainerApp/main.swift)
add_dependencies(Garim CameraExtension)
target_link_libraries(Garim PRIVATE TestPicture)
set_target_properties(Garim PROPERTIES
  XCODE_EMBED_PLUGINS CameraExtension)
add_custom_target(GarimHostBundle
  COMMAND bundle-host.sh --extension "$<TARGET_BUNDLE_DIR:CameraExtension>"
  VERBATIM)
add_dependencies(GarimHostBundle CameraExtension)
xctest_add_bundle(PictureTests TestPicture
  Tests/LibraryTests.swift)
EOF
    for f in Library Shared main Stream Extra; do
        echo "let ${f}Value = 1" >"$m/CameraExtension/$f.swift"
    done
    printf '<plist>\n<string>${GARIM_EXTENSION_MARKETING_VERSION}</string>\n</plist>\n' \
        >"$m/CameraExtension/Info.plist.in"
    printf '<plist>\n<key>com.apple.security.app-sandbox</key>\n<true/>\n</plist>\n' \
        >"$m/CameraExtension/CameraExtension.entitlements"
    printf 'extension-usage-description = Garim Camera shows the covered picture.\n' \
        >"$root/i18n/en/macos-extension.ftl"
    printf '#!/usr/bin/env bash\necho "the usage text"\n' >"$m/scripts/usage-string.sh"
    # Any few bytes: extension-inputs.sh hashes the picture, it does not read
    # its format.
    printf 'picture' >"$root/assets/not-running/not-running.png"
    cat >"$m/scripts/bundle-host.sh" <<'EOF'
#!/usr/bin/env bash
echo "before the extension"
extension_text=$("$(dirname "$0")/usage-string.sh" --message extension-usage-description \
    "$repository/i18n/en/macos-extension.ftl")
# extension-inputs: begin
plutil -replace NSSystemExtensionUsageDescription -string "$text" "$plist"
# extension-inputs: end
echo "after the extension"
EOF
    printf 'cmake -G Xcode -S x -B y -DCMAKE_OSX_ARCHITECTURES=arm64 \\\n    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 -DGARIM_RELEASE=ON\n' \
        >"$m/scripts/release.sh"
    printf 'cmake -G Xcode -S x -B y \\\n    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 \\\n    -DGARIM_RELEASE=OFF\n' \
        >"$m/scripts/build.sh"
}

# replace_line <file> <old line> <new line...>: every line equal to <old>
# becomes the <new> lines (none: it is removed).
replace_line() {
    local file=$1 old=$2 line new
    shift 2
    while IFS= read -r line; do
        if [[ $line == "$old" ]]; then
            for new in "$@"; do printf '%s\n' "$new"; done
        else
            printf '%s\n' "$line"
        fi
    done < <(lines_of "$file") >"$file.new"
    mv "$file.new" "$file"
}

# to_crlf <file>: rewrites the file with CRLF line ends.
to_crlf() {
    local line
    lines_of "$1" >"$1.lf"
    while IFS= read -r line; do printf '%s\r\n' "$line"; done <"$1.lf" >"$1"
    rm "$1.lf"
}

# end_without_a_newline <file> [line]: the file up to its first line equal
# to <line> ("# extension-inputs: end" by default), which becomes the last
# line and has no newline.
end_without_a_newline() {
    local line text="" last=${2:-"# extension-inputs: end"}
    while IFS= read -r line; do
        text+=$line$'\n'
        [[ $line != "$last" ]] || break
    done <"$1"
    printf '%s' "${text%$'\n'}" >"$1"
}

# digest_of <root>: $digest, empty when extension-inputs.sh refused.
digest_of() {
    digest=$("$inputs_script" "$1" 2>/dev/null) || digest=""
}

# About 200 comment lines of about 1 KB each: more than a pipe's buffer, so
# that a reader stopping before them leaves a writer with lines unwritten.
filler=$(printf '%01000d' 0)
bulk_lines=()
for ((i = 0; i < 200; i++)); do bulk_lines+=("# filler $i $filler"); done

# run_apart: extension-inputs.sh on $root with SIGPIPE ignored, as a CI
# runner may run it (an ignored signal stays ignored across exec); $status,
# $printed (standard output) and $err (standard error), read apart.
run_apart() {
    status=0
    err=$( (trap '' PIPE; "$inputs_script" "$root" >"$tmp/out") 2>&1 ) || status=$?
    printed=$(<"$tmp/out")
}

# prints_the_digest_alone <name>: status 0, standard output the 64 hex
# digits alone, standard error empty.
prints_the_digest_alone() {
    local ok=0
    run_apart
    [[ $status == 0 && $printed =~ ^[0-9a-f]{64}$ && -z $err ]] && ok=1
    out="status $status; stdout: $printed; stderr: $err"
    status=$((1 - ok))
    verdict "$1" 0
}

# prints_one_line <name> <how> <reason>: a fresh tree, changed by the shell
# code <how> (which sees $root and $m), is refused with status 1, nothing on
# standard output and exactly one line "extension-inputs: ..." holding
# <reason> on standard error, though the bulk follows the offending line.
prints_one_line() {
    local ok=0
    # shellcheck disable=SC2034 # read by the code in $2
    local m
    fresh "$1"
    m=$root/platform/macos
    eval "$2"
    run_apart
    [[ $status == 1 && -z $printed && $err == 'extension-inputs: '* && $err != *$'\n'* &&
        $err == *"$3"* ]] && ok=1
    out="status $status; stdout: $printed; stderr: $err"
    status=$((1 - ok))
    verdict "$1" 0
}

# changes <name> <how>: a fresh tree, changed by the shell code <how>
# (which sees $root and $m), must give a digest other than a fresh tree's.
# unchanged <name> <how>: must give the same digest.
compare() {
    local name=$1 how=$2 want=$3 base
    # shellcheck disable=SC2034 # read by the code in $how
    local m
    fresh "$name-base"
    digest_of "$root"
    base=$digest
    fresh "$name"
    m=$root/platform/macos
    eval "$how"
    digest_of "$root"
    status=0 out="base $base, changed ${digest:-(refused)}"
    if [[ -z $base || -z $digest ]]; then
        status=2
    elif [[ $want == differs && $digest == "$base" ]] || [[ $want == same && $digest != "$base" ]]; then
        status=1
    fi
    verdict "$name" 0
}
changes() { compare "$1" "$2" differs; }
unchanged() { compare "$1" "$2" same; }

# ---- cases: the digest ----------------------------------------------------

fresh a_clean_tree_gives_a_digest
prints_the_digest_alone a_clean_tree_gives_a_digest

changes a_changed_source_line 'echo "let more = 2" >>"$m/CameraExtension/main.swift"'
changes a_changed_library_source_line 'echo "let more = 2" >>"$m/CameraExtension/Library.swift"'
changes a_file_added_to_the_list \
    'replace_line "$m/CMakeLists.txt" "  CameraExtension/main.swift" "  CameraExtension/main.swift" "  CameraExtension/Extra.swift"'
changes a_file_removed_from_the_list 'replace_line "$m/CMakeLists.txt" "  CameraExtension/main.swift"'
changes the_list_reordered \
    'replace_line "$m/CMakeLists.txt" "  CameraExtension/Library.swift" "  CameraExtension/Shared.swift"
     replace_line "$m/CMakeLists.txt" "  CameraExtension/Shared.swift)" "  CameraExtension/Library.swift)"'
changes a_changed_plist_template_line 'echo "<!-- more -->" >>"$m/CameraExtension/Info.plist.in"'
changes a_changed_entitlement_line \
    'replace_line "$m/CameraExtension/CameraExtension.entitlements" "<true/>" "<false/>"'
changes a_changed_fluent_line 'echo "other = more" >>"$root/i18n/en/macos-extension.ftl"'
changes a_changed_usage_string_script 'echo "echo more" >>"$m/scripts/usage-string.sh"'
changes a_changed_line_inside_the_marked_cmake_block \
    'replace_line "$m/CMakeLists.txt" "  OUTPUT_NAME \${GARIM_EXTENSION_ID})" "  OUTPUT_NAME other)"'
changes a_changed_line_inside_the_marked_bundle_host_block \
    'replace_line "$m/scripts/bundle-host.sh" "plutil -replace NSSystemExtensionUsageDescription -string \"\$text\" \"\$plist\"" "plutil -remove X"'
changes a_changed_deployment_target \
    'replace_line "$m/scripts/release.sh" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 -DGARIM_RELEASE=ON" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 -DGARIM_RELEASE=ON"
     replace_line "$m/scripts/build.sh" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 \\" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 \\"'
changes a_changed_not_running_picture 'printf "another picture" >"$root/assets/not-running/not-running.png"'
changes a_not_running_picture_of_one_more_byte 'printf "picture\n" >"$root/assets/not-running/not-running.png"'
# The same seven bytes' length as the fresh tree's "picture": the content
# counts, not the size.
changes a_not_running_picture_of_the_same_length 'printf "Picture" >"$root/assets/not-running/not-running.png"'
changes a_changed_message_id_of_the_extension_text \
    'replace_line "$m/scripts/bundle-host.sh" "extension_text=\$(\"\$(dirname \"\$0\")/usage-string.sh\" --message extension-usage-description \\" "extension_text=\$(\"\$(dirname \"\$0\")/usage-string.sh\" --message other-description \\"'
changes a_changed_fluent_file_of_the_extension_text \
    'replace_line "$m/scripts/bundle-host.sh" "    \"\$repository/i18n/en/macos-extension.ftl\")" "    \"\$repository/i18n/en/macos.ftl\")"'
unchanged a_changed_line_outside_the_marked_cmake_block_changes_nothing \
    'replace_line "$m/CMakeLists.txt" "  ContainerApp/main.swift)" "  ContainerApp/main.swift" "  ContainerApp/Other.swift)"'
unchanged a_changed_line_outside_the_marked_bundle_host_block_changes_nothing \
    'replace_line "$m/scripts/bundle-host.sh" "echo \"after the extension\"" "echo \"after\""'
# The digest names repository paths only, never where the checkout is.
unchanged the_same_tree_at_another_path_gives_the_same_digest ':'
unchanged an_unlisted_source_changes_nothing 'echo "let more = 2" >>"$m/CameraExtension/Extra.swift"'
# The end marker as the last line, without a newline: a loop that dropped a
# last line without one would miss the marker and refuse the tree.
unchanged inputs_without_a_final_newline_give_the_same_digest \
    'end_without_a_newline "$m/CMakeLists.txt"; end_without_a_newline "$m/scripts/bundle-host.sh"'
unchanged crlf_inputs_give_the_same_digest_as_lf \
    'for f in CMakeLists.txt CameraExtension/main.swift CameraExtension/Library.swift CameraExtension/Info.plist.in \
         CameraExtension/CameraExtension.entitlements scripts/usage-string.sh scripts/bundle-host.sh \
         scripts/release.sh scripts/build.sh; do to_crlf "$m/$f"; done
     to_crlf "$root/i18n/en/macos-extension.ftl"'

# The extension_text assignment as the file's last lines, the last without
# a newline: a reader that dropped it would hash one line fewer.
unchanged extension_text_as_the_last_line_without_a_newline_is_hashed \
    'replace_line "$m/scripts/bundle-host.sh" "    \"\$repository/i18n/en/macos-extension.ftl\")"
     replace_line "$m/scripts/bundle-host.sh" "extension_text=\$(\"\$(dirname \"\$0\")/usage-string.sh\" --message extension-usage-description \\"
     printf "%s\n%s" "extension_text=\$(\"\$(dirname \"\$0\")/usage-string.sh\" --message extension-usage-description \\" \
         "    \"\$repository/i18n/en/macos-extension.ftl\")" >>"$m/scripts/bundle-host.sh"'

# refused <name> <how> <pattern>: a fresh tree, changed by <how>, is refused
# by extension-inputs.sh with exit 1 and a message holding <pattern>.
refused() {
    # shellcheck disable=SC2034 # read by the code in $2
    local m
    fresh "$1"
    m=$root/platform/macos
    eval "$2"
    run "$inputs_script" "$root"
    verdict "$1" 1 "$3"
}

refused a_missing_cmake_marker_fails 'replace_line "$m/CMakeLists.txt" "# extension-inputs: end"' \
    'CMakeLists.txt'
refused a_doubled_cmake_marker_fails \
    'replace_line "$m/CMakeLists.txt" "# extension-inputs: begin" "# extension-inputs: begin" "# extension-inputs: begin"' \
    'CMakeLists.txt'
refused a_missing_bundle_host_marker_fails 'replace_line "$m/scripts/bundle-host.sh" "# extension-inputs: begin"' \
    'bundle-host.sh'
refused a_doubled_bundle_host_marker_fails \
    'replace_line "$m/scripts/bundle-host.sh" "# extension-inputs: end" "# extension-inputs: end" "# extension-inputs: end"' \
    'bundle-host.sh'
refused markers_in_the_wrong_order_fail \
    'replace_line "$m/scripts/bundle-host.sh" "# extension-inputs: begin" "# extension-inputs: end"
     replace_line "$m/scripts/bundle-host.sh" "echo \"after the extension\"" "# extension-inputs: begin"' \
    'bundle-host.sh'
refused the_extension_as_a_first_argument_outside_the_block_fails \
    'echo "set_target_properties(CameraExtension PROPERTIES OUTPUT_NAME x)" >>"$m/CMakeLists.txt"' \
    'set_target_properties(CameraExtension'
refused the_library_as_a_first_argument_outside_the_block_fails \
    'echo "target_sources(TestPicture PRIVATE CameraExtension/Extra.swift)" >>"$m/CMakeLists.txt"' \
    'target_sources(TestPicture'
refused a_multi_line_call_outside_the_block_fails \
    'printf "target_sources(\n  TestPicture\n  PRIVATE CameraExtension/Extra.swift)\n" >>"$m/CMakeLists.txt"' \
    'TestPicture'
refused a_multi_line_call_with_the_extension_outside_the_block_fails \
    'printf "target_compile_options(\n\tCameraExtension)\n" >>"$m/CMakeLists.txt"' \
    'CameraExtension'
refused set_property_on_the_extension_outside_the_block_fails \
    'echo "set_property(TARGET CameraExtension PROPERTY X Y)" >>"$m/CMakeLists.txt"' \
    'set_property(TARGET CameraExtension'
refused set_property_on_the_library_outside_the_block_fails \
    'echo "set_property(TARGET TestPicture PROPERTY X Y)" >>"$m/CMakeLists.txt"' \
    'set_property(TARGET TestPicture'
# Lines outside the block that would change the built extension, each named
# by its line number.
refused a_custom_command_on_the_extension_outside_the_block_fails \
    'echo "add_custom_command(TARGET CameraExtension POST_BUILD COMMAND touch x)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused the_extension_after_another_target_in_set_target_properties_fails \
    'echo "set_target_properties(Garim CameraExtension PROPERTIES OUTPUT_NAME x)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused the_extension_after_another_target_in_set_property_fails \
    'echo "set_property(TARGET Garim CameraExtension PROPERTY X Y)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused a_quoted_target_name_outside_the_block_fails \
    'echo "target_sources(\"CameraExtension\" PRIVATE x.swift)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused a_comment_before_the_target_name_outside_the_block_fails \
    'printf "target_sources(\n  # the extension\n  CameraExtension PRIVATE x.swift)\n" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:32:'
refused a_target_name_in_a_variable_outside_the_block_fails \
    'echo "set(_t CameraExtension)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused source_file_properties_outside_the_block_fail \
    'echo "set_source_files_properties(x.swift PROPERTIES COMPILE_FLAGS -Onone)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused a_later_xcode_attribute_outside_the_block_fails \
    'echo "set(CMAKE_XCODE_ATTRIBUTE_SWIFT_VERSION 6.0)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused source_file_properties_inside_the_block_fail \
    'replace_line "$m/CMakeLists.txt" "# extension-inputs: end" "set_source_files_properties(x.swift PROPERTIES COMPILE_FLAGS -Onone)" "# extension-inputs: end"' \
    'CMakeLists.txt:16:'
refused an_extra_source_inside_the_block_fails \
    'replace_line "$m/CMakeLists.txt" "# extension-inputs: end" "target_sources(TestPicture PRIVATE CameraExtension/Extra.swift)" "# extension-inputs: end"' \
    'a source outside the lists'
refused a_source_in_a_subdirectory_inside_the_block_fails \
    'replace_line "$m/CMakeLists.txt" "# extension-inputs: end" "target_sources(CameraExtension PRIVATE CameraExtension/Sub/X.swift)" "# extension-inputs: end"' \
    'a source outside the lists'
refused a_source_from_another_directory_inside_the_block_fails \
    'replace_line "$m/CMakeLists.txt" "# extension-inputs: end" "target_sources(CameraExtension PRIVATE ../Shared/X.swift)" "# extension-inputs: end"' \
    'a source outside the lists'
refused later_compiler_flags_outside_the_block_fail \
    'echo "string(APPEND CMAKE_Swift_FLAGS \" -Onone\")" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused an_include_outside_the_block_fails 'echo "include(Other.cmake)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused an_include_inside_the_block_fails \
    'replace_line "$m/CMakeLists.txt" "# extension-inputs: end" "include(Other.cmake)" "# extension-inputs: end"' \
    'CMakeLists.txt:16:'
refused a_subdirectory_outside_the_block_fails 'echo "add_subdirectory(Other)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'

# accepted <name> <how>: a fresh tree, changed by <how>, gives a digest.
accepted() {
    # shellcheck disable=SC2034 # read by the code in $2
    local m
    fresh "$1"
    m=$root/platform/macos
    eval "$2"
    run "$inputs_script" "$root"
    verdict "$1" 0
}
accepted a_whole_line_comment_naming_the_targets_outside_the_block_passes \
    'printf "# CameraExtension and TestPicture: add_custom_command(TARGET CameraExtension)\n  # set(CMAKE_XCODE_ATTRIBUTE_X 1) set_source_files_properties(x)\n" >>"$m/CMakeLists.txt"'
accepted a_path_under_the_extension_directory_outside_the_block_passes \
    'echo "set(GARIM_TOOL_PLIST \${CMAKE_CURRENT_SOURCE_DIR}/CameraExtension/Info.plist.in)" >>"$m/CMakeLists.txt"'
run "$inputs_script" "$repository"
verdict the_real_cmake_files_mentions_outside_the_block_pass 0

refused a_bundle_host_without_the_extension_text_assignment_fails \
    'replace_line "$m/scripts/bundle-host.sh" "    \"\$repository/i18n/en/macos-extension.ftl\")"
     replace_line "$m/scripts/bundle-host.sh" "extension_text=\$(\"\$(dirname \"\$0\")/usage-string.sh\" --message extension-usage-description \\"' \
    'extension_text'
refused a_second_write_into_the_bundled_extension_after_the_block_fails \
    'echo "plutil -replace X -string y \"\$embedded/Contents/Info.plist\"" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9:'
refused a_braced_bundled_extension_variable_after_the_block_fails \
    'echo "rm \"\${embedded}/Contents/Resources/x\"" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9:'
refused a_copy_into_the_bundled_extension_after_the_block_fails \
    'echo "cp x \"\$contents/Library/SystemExtensions/e.systemextension/Contents/Resources/\"" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9:'
accepted the_bundle_host_lines_that_place_the_extension_pass \
    'printf "%s\n" "mkdir -p \"\$contents/MacOS\" \"\$contents/Frameworks\" \"\$contents/Library/SystemExtensions\" \\" \
         "    \"\$licenses/onnxruntime\"" \
         "  ditto \"\$extension\" \"\$contents/Library/SystemExtensions/\$(basename \"\$extension\")\"" \
         >>"$m/scripts/bundle-host.sh"'
accepted a_whole_line_comment_naming_the_bundled_extension_passes \
    'echo "  # \$embedded and \${embedded} under SystemExtensions/" >>"$m/scripts/bundle-host.sh"'
refused a_swift_path_outside_the_block_fails \
    'echo "set(EXTRA CameraExtension/Extra.swift)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused a_later_osx_setting_outside_the_block_fails \
    'echo "set(CMAKE_OSX_ARCHITECTURES x86_64)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused compile_definitions_outside_the_block_fail \
    'echo "add_compile_definitions(FOO)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused compile_options_outside_the_block_fail \
    'echo "add_compile_options(-Onone)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'
refused a_forbidden_last_line_without_a_newline_fails \
    'printf "%s" "add_compile_options(-Onone)" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30: add_compile_options'
refused a_forbidden_bundle_host_last_line_without_a_newline_fails \
    'printf "%s" "rm \"\$embedded/x\"" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9: the bundled extension is named outside the marked block: rm "$embedded/x"'
# The second list closed on the last line, without a newline: read to its
# close, so the tree is refused for its missing end marker, not for an
# unclosed list. (The list cannot close the last line of a tree that
# passes: it must stand inside the block, so the end marker follows it.)
refused a_list_closed_on_the_last_line_without_a_newline_is_read \
    'end_without_a_newline "$m/CMakeLists.txt" "  CameraExtension/Stream.swift)"' \
    "'# extension-inputs: end' (0)"
# The start line again as the last line, without a newline: counted.
refused a_start_line_repeated_as_the_last_line_without_a_newline_fails \
    'printf "%s" "add_executable(CameraExtension" >>"$m/CMakeLists.txt"' \
    "'add_executable(CameraExtension' appears 2 times"
# A CRLF bundle-host.sh naming the bundled extension inside its block: the
# markers are recognised, so the line counts as inside.
accepted crlf_bundle_host_naming_the_extension_inside_the_block_passes \
    'replace_line "$m/scripts/bundle-host.sh" "plutil -replace NSSystemExtensionUsageDescription -string \"\$text\" \"\$plist\"" \
         "plutil -replace NSSystemExtensionUsageDescription -string \"\$text\" \"\$plist\"" "rm \"\$embedded/x\""
     to_crlf "$m/scripts/bundle-host.sh"'
refused the_allowed_ditto_line_with_more_on_it_fails \
    'echo "ditto \"\$extension\" \"\$contents/Library/SystemExtensions/\$(basename \"\$extension\")\"; plutil -replace X -string y \"\$embedded/Contents/Info.plist\"" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9:'
refused a_missing_listed_source_fails 'rm "$m/CameraExtension/Stream.swift"' \
    'CameraExtension/Stream.swift is listed but does not exist'
if [[ $(id -u) -eq 0 ]]; then
    echo "ok   an_unreadable_input_fails (skipped as root)"
else
    refused an_unreadable_input_fails 'chmod 000 "$m/CameraExtension/CameraExtension.entitlements"' \
        'platform/macos/CameraExtension/CameraExtension.entitlements is missing or cannot be read'
    chmod 644 "$root/platform/macos/CameraExtension/CameraExtension.entitlements"
fi
refused a_missing_entitlements_file_fails 'rm "$m/CameraExtension/CameraExtension.entitlements"' \
    'CameraExtension.entitlements'
refused two_deployment_targets_in_release_sh_fail \
    'echo "cmake -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3" >>"$m/scripts/release.sh"' \
    'release.sh'
refused no_deployment_target_in_release_sh_fails \
    'replace_line "$m/scripts/release.sh" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 -DGARIM_RELEASE=ON" "    -DGARIM_RELEASE=ON"' \
    'release.sh'
refused another_deployment_target_in_build_sh_fails \
    'replace_line "$m/scripts/build.sh" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 \\" "    -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 \\"' \
    'build.sh'

# The allowed mentions outside the block are in every fresh tree; a fresh
# tree passing (a_clean_tree_gives_a_digest) is that case.

# The picture is binary: its bytes go into the digest as one hash line, so
# a NUL, a CR or no final newline neither breaks the digest nor prints.
fresh a_binary_not_running_picture_gives_the_digest_alone
printf '\211PNG\r\n\032\n\000\000\000\rIHDR' >"$root/assets/not-running/not-running.png"
prints_the_digest_alone a_binary_not_running_picture_gives_the_digest_alone

refused a_missing_not_running_picture_fails 'rm "$root/assets/not-running/not-running.png"' \
    'assets/not-running/not-running.png is missing or cannot be read'
refused a_not_running_picture_that_is_a_directory_fails \
    'rm "$root/assets/not-running/not-running.png"; mkdir "$root/assets/not-running/not-running.png"' \
    'assets/not-running/not-running.png is missing or cannot be read'
# The picture enters the bundled extension only inside the marked block.
refused a_copy_of_the_picture_after_the_block_fails \
    'echo "cp \"\$repository/assets/not-running/not-running.png\" \"\$out/x.png\"" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9: the not-running picture is named outside the marked block'
refused a_copy_of_the_picture_before_the_block_fails \
    'replace_line "$m/scripts/bundle-host.sh" "echo \"before the extension\"" "cp \"\$repository/assets/not-running/\"* x"' \
    'bundle-host.sh:2: the not-running picture is named outside the marked block'
accepted a_whole_line_comment_naming_the_picture_after_the_block_passes \
    'echo "  # assets/not-running/not-running.png is copied in the block above" >>"$m/scripts/bundle-host.sh"'
accepted the_picture_copied_inside_the_block_passes \
    'replace_line "$m/scripts/bundle-host.sh" "# extension-inputs: end" \
         "cp \"\$repository/assets/not-running/not-running.png\" \"\$embedded/Contents/Resources/not-running.png\"" \
         "# extension-inputs: end"'

# ---- cases: what extension-inputs.sh prints ------------------------------

fresh a_reader_that_stops_early_leaves_no_broken_pipe
replace_line "$root/platform/macos/CMakeLists.txt" "  CameraExtension/Stream.swift)" \
    "  CameraExtension/Stream.swift)" "${bulk_lines[@]}"
prints_the_digest_alone a_reader_that_stops_early_leaves_no_broken_pipe

prints_one_line a_failing_rule_prints_one_line \
    'replace_line "$m/CMakeLists.txt" "  CameraExtension/Library.swift" "  CameraExtension/Missing.swift"
     replace_line "$m/CMakeLists.txt" "  CameraExtension/Stream.swift)" "  CameraExtension/Stream.swift)" "${bulk_lines[@]}"' \
    'CameraExtension/Missing.swift is listed but does not exist'
prints_one_line a_bundle_host_rule_failure_prints_one_line \
    'printf "%s\n" "rm \"\$embedded/x\"" "${bulk_lines[@]}" >>"$m/scripts/bundle-host.sh"' \
    'bundle-host.sh:9:'
prints_one_line a_cmake_rule_failure_prints_one_line \
    'printf "%s\n" "add_compile_options(-Onone)" "${bulk_lines[@]}" >>"$m/CMakeLists.txt"' \
    'CMakeLists.txt:30:'

# ---- cases: against a base revision --------------------------------------

# set_version <root> <version> [profile-expires, default 2044-08-09]: the
# VERSION file with <version>, the tree's digest and the date.
set_version() {
    local d
    d=$("$inputs_script" "$1")
    printf 'version = %s\ninputs = %s\nprofile-expires = %s\n' "$2" "$d" "${3:-2044-08-09}" >"$1/$version_path"
}

# based <name> <base version, or "none">: a fresh tree committed as the
# base in a git repository of its own; $base is the commit.
based() {
    fresh "$1"
    if [[ $2 != none ]]; then set_version "$root" "$2"; fi
    "${fixture_git[@]}" -C "$root" init -q
    "${fixture_git[@]}" -C "$root" add -A
    fixture_commit "$root"
    base=$("${fixture_git[@]}" -C "$root" rev-parse HEAD)
}
# fixture_commit <root>: a commit with an identity of its own.
fixture_commit() {
    "${fixture_git[@]}" -C "$1" -c user.name=fixture -c user.email=fixture@example.invalid \
        -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -q -m fixture
}

# The fixture repositories' git reads no configuration of the user's or
# the system's; check_base runs it too while the self-tests run.
fixture_git=(env GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git)
git_command=("${fixture_git[@]}")

# tree_check <root> <base> <ci>: both checks, as on the real tree.
tree_check() {
    check_digest "$1" || return 1
    check_base "$@"
}

based no_file_at_the_base_passes none
set_version "$root" 1.0.0
run tree_check "$root" "$base" 0
verdict no_file_at_the_base_passes 0 'nothing to compare with'

based inputs_changed_and_version_same_fails 1.0.0
echo "let more = 2" >>"$root/platform/macos/CameraExtension/main.swift"
set_version "$root" 1.0.0
run tree_check "$root" "$base" 0
verdict inputs_changed_and_version_same_fails 1 'inputs changed and the version did not'

based inputs_changed_and_not_recorded_fails 1.0.0
echo "let more = 2" >>"$root/platform/macos/CameraExtension/main.swift"
run tree_check "$root" "$base" 0
verdict inputs_changed_and_not_recorded_fails 1 "the extension's inputs changed: raise"

based version_lowered_fails 2.0.0
set_version "$root" 1.9.9
run tree_check "$root" "$base" 0
verdict version_lowered_fails 1 'the version was lowered'

based version_raised_with_new_inputs_passes 1.0.0
echo "let more = 2" >>"$root/platform/macos/CameraExtension/main.swift"
set_version "$root" 1.0.1
run tree_check "$root" "$base" 0
verdict version_raised_with_new_inputs_passes 0 'fine'

# Numbers, not text: 1.10.0 is above 1.9.0.
based version_raised_alone_passes 1.9.0
set_version "$root" 1.10.0
run tree_check "$root" "$base" 0
verdict version_raised_alone_passes 0 'fine'

based a_malformed_version_file_at_the_base_fails 1.0.0
printf 'version = 1.0.0\n' >"$root/$version_path"
"${fixture_git[@]}" -C "$root" add -A
fixture_commit "$root"
base=$("${fixture_git[@]}" -C "$root" rev-parse HEAD)
set_version "$root" 1.0.1
run tree_check "$root" "$base" 0
verdict a_malformed_version_file_at_the_base_fails 1 "the VERSION file at the base ($base) is not usable: "

# The date is that of the profile the version was first released with, so
# it changes only with the version.
based the_date_changed_without_the_version_fails 1.0.0
set_version "$root" 1.0.0 2045-01-01
run tree_check "$root" "$base" 0
verdict the_date_changed_without_the_version_fails 1 'profile-expires changed and the version did not'

based the_date_changed_with_the_version_passes 1.0.0
set_version "$root" 1.0.1 2045-01-01
run tree_check "$root" "$base" 0
verdict the_date_changed_with_the_version_passes 0 'fine'

based the_date_unchanged_passes 1.0.0
run tree_check "$root" "$base" 0
verdict the_date_unchanged_passes 0 'fine'

# A base of the older form, two lines and no date (the commit before the
# date was recorded): read, and the date's rule does not apply to it.
based a_base_of_two_lines_under_a_tree_of_three_passes none
printf 'version = 1.0.0\ninputs = %s\n' "$("$inputs_script" "$root")" >"$root/$version_path"
"${fixture_git[@]}" -C "$root" add -A
fixture_commit "$root"
base=$("${fixture_git[@]}" -C "$root" rev-parse HEAD)
set_version "$root" 1.0.0
run tree_check "$root" "$base" 1
verdict a_base_of_two_lines_under_a_tree_of_three_passes 0 'fine'

based ci_with_no_base_fails 1.0.0
run tree_check "$root" "" 1
verdict ci_with_no_base_fails 1 'no base to compare the extension'"'"'s version with (set GARIM_EXTENSION_BASE)'

based ci_with_an_unreadable_base_fails 1.0.0
run tree_check "$root" no-such-revision 1
verdict ci_with_an_unreadable_base_fails 1 'cannot be read'

based no_ci_and_no_base_prints_the_skip_line 1.0.0
run tree_check "$root" "" 0
verdict no_ci_and_no_base_prints_the_skip_line 0 'skipped: no base'

based no_ci_and_an_unreadable_base_prints_the_skip_line 1.0.0
run tree_check "$root" no-such-revision 0
verdict no_ci_and_an_unreadable_base_prints_the_skip_line 0 'skipped: the base revision'

# ---- the real check -------------------------------------------------------

ci=0
[[ ${CI:-} != true ]] || ci=1
git_command=(git)
run check_digest "$repository"
verdict the_extension_inputs_match_the_version_file 0
run check_base "$repository" "${GARIM_EXTENSION_BASE:-}" "$ci"
verdict the_extension_version_rose_with_its_inputs 0
[[ -z $out ]] || echo "     $out"

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
