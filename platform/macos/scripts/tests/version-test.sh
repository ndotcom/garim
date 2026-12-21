#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for the bundles' version sources: Config/Version.cmake (what the
# build reads) and scripts/workspace-version.sh (what check-bundle.sh reads)
# both take `version` from the [workspace.package] table of a Cargo.toml;
# Config/Version.cmake and scripts/extension-version.sh both read the camera
# extension's own CameraExtension/VERSION file.
# Every manifest and VERSION case runs through both readers, and a case
# fails when the two disagree, so that the build and its check cannot drift
# apart.
#
# CMake runs on a throwaway project, `project(VersionTest LANGUAGES NONE)`,
# with the default generator: no Xcode and no compiler, but CMake's real
# cache, which the release and development cases depend on.
#
# usage: scripts/tests/version-test.sh     (macOS or Linux with cmake)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

macos=$(cd "$(dirname "$0")/../.." && pwd)
repository=$(cd "$macos/../.." && pwd)
reader=$macos/scripts/workspace-version.sh
tmp=$(mktemp -d "${TMPDIR:-/tmp}/version-test.XXXXXX")
cleanup() {
    local final=$?
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
extension_reader=$macos/scripts/extension-version.sh
mkdir "$tmp/project" "$tmp/manifests" "$tmp/versions" "$tmp/build" "$tmp/stubs"
cat >"$tmp/project/CMakeLists.txt" <<EOF
cmake_minimum_required(VERSION 3.28)
project(VersionTest LANGUAGES NONE)
include("$macos/Config/Version.cmake")
message(STATUS "garim-version marketing=\${GARIM_MARKETING_VERSION} build=\${GARIM_BUILD_NUMBER} extension=\${GARIM_EXTENSION_MARKETING_VERSION} extension-build=\${GARIM_EXTENSION_BUILD_NUMBER}")
EOF

# configure <build dir> <manifest> [-D...]: $status, $out, and $marketing,
# $build, $extension and $extension_build from the project's message (empty
# when it was not printed).
configure() {
    local line
    status=0 marketing="" build="" extension="" extension_build=""
    out=$(cmake -S "$tmp/project" -B "$1" -DGARIM_WORKSPACE_MANIFEST="$2" "${@:3}" 2>&1) || status=$?
    while IFS= read -r line; do
        line=${line%$'\r'}
        if [[ $line =~ garim-version\ marketing=([^ ]*)\ build=([^ ]*)\ extension=([^ ]*)\ extension-build=(.*)$ ]]; then
            marketing=${BASH_REMATCH[1]}
            build=${BASH_REMATCH[2]}
            extension=${BASH_REMATCH[3]}
            extension_build=${BASH_REMATCH[4]}
        fi
    done <<<"$out"
}

# manifest <name> <printf format> [arguments...]: $tmp/manifests/<name>.toml.
manifest() {
    local name=$1
    shift
    # shellcheck disable=SC2059 # the format is the fixture's text
    printf "$@" >"$tmp/manifests/$name.toml"
    path=$tmp/manifests/$name.toml
}

# report <case> <ok 0|1> [detail]
report() {
    if (($2)); then
        echo "ok   $1"
    else
        echo "FAIL $1${3:+ ($3)}"
        failures=$((failures + 1))
    fi
}

# parse_both <case> <manifest>: $by_cmake and $by_shell, each the version
# read or "!refused".
parse_both() {
    local shell_status=0 value
    configure "$tmp/build/$1" "$2" -DGARIM_BUILD_NUMBER=1
    if ((status == 0)); then by_cmake=$marketing; else by_cmake='!refused'; fi
    value=$("$reader" "$2" 2>/dev/null) || shell_status=$?
    value=${value%$'\r'}
    if ((shell_status == 0)); then by_shell=$value; else by_shell='!refused'; fi
    # A refusal is exit 1; anything else (64, a missing script) is no answer.
    if ((shell_status != 0 && shell_status != 1)); then by_shell="exit $shell_status"; fi
}

# both <case> <manifest> <want | !refused>: CMake and workspace-version.sh
# must each give <want>.
both() {
    parse_both "$1" "$2"
    ok=0
    [[ $by_cmake == "$3" && $by_shell == "$3" ]] && ok=1
    report "$1" $ok "wanted $3; cmake: $by_cmake; workspace-version.sh: $by_shell"
}

# ---- cases: both parsers --------------------------------------------------

manifest plain '[workspace]\nmembers = ["crates/a"]\n\n[workspace.package]\nversion = "1.2.3"\nedition = "2024"\n'
both reads_the_workspace_version "$path" 1.2.3

manifest crlf '[workspace]\r\nmembers = []\r\n\r\n[workspace.package]\r\nversion = "1.2.3"\r\nedition = "2024"\r\n'
both crlf_lines_read_the_same "$path" 1.2.3

manifest bom '\357\273\277[workspace.package]\nversion = "0.1.0"\n'
both a_bom_reads_the_same "$path" 0.1.0

manifest non_ascii '[workspace.package]\n# 가림: the façade covers the face\nversion = "0.2.0"\n'
both non_ascii_text_in_the_table_reads_the_same "$path" 0.2.0

manifest header '[workspace]\n  [ workspace.package ]  # the shared version\n\tversion\t=  "2.0.0"   # bumped at a release\n'
both a_header_with_spaces_and_a_comment_is_the_table "$path" 2.0.0

manifest another '[package]\nname = "x"\nversion = "9.9.9"\n\n[workspace.package]\nedition = "2024"\nversion = "1.0.0"\n'
both another_tables_version_before_it_is_ignored "$path" 1.0.0

manifest commented '[workspace.package]\n# version = "9.9.9"\nversion = "1.0.0"\n'
both a_commented_version_inside_the_table_is_ignored "$path" 1.0.0

manifest after '[workspace.package]\nedition = "2024"\n\n[package]\nversion = "1.0.0"\n'
both a_version_after_the_table_is_not_taken "$path" '!refused'

manifest suffix '[workspace.package]\nversion = "1.0.0-beta.1"\n'
both a_suffix_is_refused "$path" '!refused'
manifest fourth '[workspace.package]\nversion = "1.0.0.1"\n'
both a_fourth_part_is_refused "$path" '!refused'
manifest two '[workspace.package]\nversion = "1.0"\n'
both two_parts_are_refused "$path" '!refused'
manifest zero '[workspace.package]\nversion = "01.0.0"\n'
both a_leading_zero_is_refused "$path" '!refused'

manifest missing '[workspace]\nmembers = []\n\n[package]\nversion = "1.0.0"\n'
both a_missing_table_is_refused "$path" '!refused'

manifest single "[workspace.package]\nversion = '1.0.0'\n"
both a_single_quoted_value_is_refused "$path" '!refused'

# CMake's file(STRINGS) returns a list, so a ';' would split a line; both
# parsers refuse it anywhere, also after the table they read.
manifest semicolon_header '[workspace.package]\nversion = "1.0.0"\n\n[a;b]\n'
both "a_semicolon_on_a_header_or_version_line_is_refused (header)" "$path" '!refused'
manifest semicolon_version '[workspace.package]\nversion = "1.0.0"\n\n[other]\nversion = "1;2"\n'
both "a_semicolon_on_a_header_or_version_line_is_refused (version line)" "$path" '!refused'

# awk takes an argument with '=' for a variable assignment and would then
# read stdin; check-bundle.sh passes --workspace-manifest through as given.
manifest 'v=1' '[workspace.package]\nversion = "1.0.0"\n'
configure "$tmp/build/equals" "$path" -DGARIM_BUILD_NUMBER=1
by_cmake='!refused'
((status != 0)) || by_cmake=$marketing
by_shell=$(cd "$tmp/manifests" && "$reader" v=1.toml </dev/null 2>/dev/null) || by_shell='!refused'
ok=0
[[ $by_cmake == 1.0.0 && $by_shell == 1.0.0 ]] && ok=1
report a_relative_manifest_named_with_an_equals_sign_reads_the_same $ok \
    "cmake: $by_cmake; workspace-version.sh: $by_shell"

parse_both the_repository_manifest_reads_as_x_y_z "$repository/Cargo.toml"
ok=0
[[ $by_cmake == "$by_shell" && $by_cmake =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] && ok=1
report the_repository_manifest_reads_as_x_y_z $ok "cmake: $by_cmake; workspace-version.sh: $by_shell"

# ---- cases: workspace-version.sh only -------------------------------------

manifest usage '[workspace.package]\nversion = "1.0.0"\n'
s1=0 s2=0
"$reader" >/dev/null 2>&1 || s1=$?
"$reader" "$path" "$path" >/dev/null 2>&1 || s2=$?
ok=0
[[ $s1 == 64 && $s2 == 64 ]] && ok=1
report no_argument_is_bad_usage $ok "no argument: exit $s1; two: exit $s2"

s1=0 s2=0
e1=$("$reader" "$tmp/manifests/absent.toml" 2>&1 >/dev/null) || s1=$?
e2=$("$reader" "$tmp/manifests" 2>&1 >/dev/null) || s2=$?
ok=0
[[ $s1 == 1 && $s2 == 1 && $e1 == *'cannot be read'* && $e2 == *'cannot be read'* ]] && ok=1
report an_unreadable_file_is_refused $ok "absent: exit $s1; a directory: exit $s2"

# ---- cases: Version.cmake's build number ----------------------------------

manifest release '[workspace.package]\nversion = "1.2.3"\n'
release=$path
manifest zeros '[workspace.package]\nversion = "0.0.0"\n'
zeros=$path

configure "$tmp/build/release" "$release" -DGARIM_RELEASE=ON
ok=0
[[ $status == 0 && $marketing == 1.2.3 && $build == 1.2.3 ]] && ok=1
report release_makes_the_build_number_the_version $ok "status $status, $marketing/$build"

configure "$tmp/build/release-zeros" "$zeros" -DGARIM_RELEASE=ON
ok=0
[[ $status == 0 && $marketing == 0.0.0 && $build == 0.0.0 ]] && ok=1
report release_accepts_0_0_0 $ok "status $status, $marketing/$build"

configure "$tmp/build/development" "$release" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER=42
ok=0
[[ $status == 0 && $marketing == 1.2.3 && $build == 42 ]] && ok=1
report development_keeps_the_number_passed $ok "status $status, $marketing/$build"

ok=1 detail=""
for number in 7 7.1 7.1.2; do
    configure "$tmp/build/development-$number" "$release" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER="$number"
    [[ $status == 0 && $build == "$number" ]] || { ok=0 detail+=" $number: status $status, build '$build';"; }
done
report development_accepts_one_to_three_integers $ok "$detail"

ok=1 detail=""
for number in 1.2.3.4 1a ''; do
    configure "$tmp/build/development-refused-${number:-empty}" "$release" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER="$number"
    [[ $status != 0 ]] || { ok=0 detail+=" '$number' was accepted;"; }
done
report development_refuses_four_parts_letters_and_empty $ok "$detail"

# A release configured over a build.sh directory would carry its cached number.
configure "$tmp/build/stale" "$release" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER=5
first=$status
configure "$tmp/build/stale" "$release" -DGARIM_RELEASE=ON
ok=0
[[ $first == 0 && $status != 0 ]] && ok=1
report release_over_a_cached_build_number_is_refused $ok "first status $first, then $status"

# The release's build number is not cached, so a development configure in
# the same directory needs its own number and keeps the one it is given.
configure "$tmp/build/after-release" "$release" -DGARIM_RELEASE=ON
first=$status
configure "$tmp/build/after-release" "$release" -DGARIM_RELEASE=OFF
second=$status
configure "$tmp/build/after-release" "$release" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER=5
ok=0
[[ $first == 0 && $second != 0 && $status == 0 && $build == 5 ]] && ok=1
report off_after_release_in_the_same_directory_does_not_inherit $ok \
    "release $first, off without a number $second, off with 5: $status, build '$build'"

# ---- cases: the extension's VERSION file, both readers --------------------

digest=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
expires=2044-08-09

# version_file <name> <printf format> [arguments...]: $tmp/versions/<name>.
version_file() {
    local name=$1
    shift
    # shellcheck disable=SC2059 # the format is the fixture's text
    printf "$@" >"$tmp/versions/$name"
    path=$tmp/versions/$name
}

# extension_both <case> <VERSION file> <want | !refused>: CMake (through
# the GARIM_EXTENSION_VERSION_FILE seam) and extension-version.sh must each
# give <want>.
extension_both() {
    local shell_status=0 value
    configure "$tmp/build/extension-$1" "$release_manifest" -DGARIM_BUILD_NUMBER=1 \
        -DGARIM_EXTENSION_VERSION_FILE="$2"
    if ((status == 0)); then by_cmake=$extension; else by_cmake='!refused'; fi
    value=$("$extension_reader" "$2" 2>/dev/null) || shell_status=$?
    value=${value%$'\r'}
    if ((shell_status == 0)); then by_shell=$value; else by_shell='!refused'; fi
    if ((shell_status != 0 && shell_status != 1)); then by_shell="exit $shell_status"; fi
    ok=0
    [[ $by_cmake == "$3" && $by_shell == "$3" ]] && ok=1
    report "$1" $ok "wanted $3; cmake: $by_cmake; extension-version.sh: $by_shell"
}

manifest release_manifest '[workspace.package]\nversion = "1.2.3"\n'
release_manifest=$path

version_file good 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\n' "$digest" "$expires"
good=$path
extension_both extension_version_reads_the_version "$good" 1.0.0
version_file crlf 'version = 2.10.0\r\ninputs = %s\r\nprofile-expires = %s\r\n' "$digest" "$expires"
extension_both extension_version_crlf_lines_read_the_same "$path" 2.10.0
version_file no_last_newline 'version = 1.0.0\ninputs = %s\nprofile-expires = %s' "$digest" "$expires"
extension_both extension_version_a_last_line_without_newline_reads_the_same "$path" 1.0.0

extension_both extension_version_a_missing_file_is_refused "$tmp/versions/absent" '!refused'
version_file only_version 'version = 1.0.0\n'
extension_both extension_version_a_missing_inputs_line_is_refused "$path" '!refused'
version_file only_inputs 'inputs = %s\n' "$digest"
extension_both extension_version_a_missing_version_line_is_refused "$path" '!refused'
# Each refusal below that is not about the number of lines has the three
# lines, the date good, so that only its own fault refuses it.
version_file doubled 'version = 1.0.0\nversion = 1.0.0\nprofile-expires = %s\n' "$expires"
extension_both extension_version_a_doubled_line_is_refused "$path" '!refused'
version_file swapped 'inputs = %s\nversion = 1.0.0\nprofile-expires = %s\n' "$digest" "$expires"
extension_both extension_version_lines_in_the_other_order_are_refused "$path" '!refused'
version_file third 'version = 1.0.0\ninputs = %s\ninputs = %s\n' "$digest" "$digest"
extension_both a_third_line_that_is_not_the_date_is_refused "$path" '!refused'
version_file fourth 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\nprofile-expires = %s\n' \
    "$digest" "$expires" "$expires"
extension_both a_fourth_line_is_refused "$path" '!refused'
version_file blank 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\n\n' "$digest" "$expires"
extension_both extension_version_a_blank_line_is_refused "$path" '!refused'
version_file comment '# the extension\nversion = 1.0.0\ninputs = %s\nprofile-expires = %s\n' "$digest" "$expires"
extension_both extension_version_a_comment_is_refused "$path" '!refused'
version_file semicolon 'version = 1.0;0\ninputs = %s\nprofile-expires = %s\n' "$digest" "$expires"
extension_both extension_version_a_semicolon_is_refused "$path" '!refused'
for bad in 1.0 01.0.0 1.0.0-rc.1 1.0.0.0 '1.0.0 '; do
    version_file "bad_version_${bad// /_}" 'version = %s\ninputs = %s\nprofile-expires = %s\n' "$bad" "$digest" "$expires"
    extension_both "extension_version_a_bad_version_is_refused ('$bad')" "$path" '!refused'
done
for bad in "${digest:1}" "${digest}0" "${digest%f}F"; do
    version_file "bad_digest_${#bad}_${bad: -1}" 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\n' "$bad" "$expires"
    extension_both "extension_version_a_bad_digest_is_refused (${#bad} characters, ends '${bad: -1}')" "$path" '!refused'
done

# The old form, two lines: the build and the strict reader refuse it; the
# base mode, which only extension-version-test.sh's base check uses, reads it
# and prints an empty date.
version_file two_lines 'version = 1.0.0\ninputs = %s\n' "$digest"
two_lines=$path
extension_both two_lines_are_refused_by_both_and_read_in_base_mode "$two_lines" '!refused'
s1=0 s2=0 s3=0
v1=$("$extension_reader" --base "$two_lines" 2>&1) || s1=$?
v2=$("$extension_reader" --base --inputs "$two_lines" 2>&1) || s2=$?
v3=$("$extension_reader" --base --profile-expires "$two_lines" 2>&1) || s3=$?
ok=0
[[ $s1 == 0 && $v1 == 1.0.0 && $s2 == 0 && $v2 == "$digest" && $s3 == 0 && -z $v3 ]] && ok=1
report "two_lines_are_refused_by_both_and_read_in_base_mode (base mode)" $ok \
    "--base: $s1 '$v1'; --base --inputs: $s2 '$v2'; --base --profile-expires: $s3 '$v3'"

# The date is held to its shape alone: nothing compares months or days, so
# an impossible date passes and every other shape is refused.
for date in 2044-08-09 2044-02-30; do
    version_file "date_${date}" 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\n' "$digest" "$date"
    extension_both "the_date_is_held_to_its_shape_only ('$date' accepted)" "$path" 1.0.0
done
n=0
for date in 2044-8-09 2044-08-9 20440809 '2044-08-09 ' '' 2044-Aug-09 abcd-ef-gh $'2044-08-0\xd9\xa9'; do
    n=$((n + 1))
    version_file "bad_date_$n" 'version = 1.0.0\ninputs = %s\nprofile-expires = %s\n' "$digest" "$date"
    extension_both "the_date_is_held_to_its_shape_only ('$date' refused)" "$path" '!refused'
done

version_file base_bad_date 'version = 1.0.0\ninputs = %s\nprofile-expires = 2044-8-09\n' "$digest"
s1=0 s2=0
"$extension_reader" --base "$path" >/dev/null 2>&1 || s1=$?
"$extension_reader" --base --profile-expires "$path" >/dev/null 2>&1 || s2=$?
ok=0
[[ $s1 == 1 && $s2 == 1 ]] && ok=1
report a_malformed_date_is_refused_in_base_mode_too $ok "--base: exit $s1; --base --profile-expires: exit $s2"

status=0
value=$("$extension_reader" --profile-expires "$good" 2>/dev/null) || status=$?
ok=0
[[ $status == 0 && $value == "$expires" ]] && ok=1
report extension_version_profile_expires_prints_the_date $ok "status $status, '$value'"

status=0
value=$("$extension_reader" --base "$good" 2>/dev/null) || status=$?
ok=0
[[ $status == 0 && $value == 1.0.0 ]] && ok=1
report extension_version_base_mode_reads_three_lines_as_the_strict_reader_does $ok "status $status, '$value'"

s1=0 s2=0 s3=0
"$extension_reader" --inputs --profile-expires "$good" >/dev/null 2>&1 || s1=$?
"$extension_reader" --profile-expires --base "$good" >/dev/null 2>&1 || s2=$?
"$extension_reader" --base --base "$good" >/dev/null 2>&1 || s3=$?
ok=0
[[ $s1 == 64 && $s2 == 64 && $s3 == 64 ]] && ok=1
report extension_version_options_in_another_combination_are_bad_usage $ok \
    "--inputs --profile-expires: $s1; --profile-expires --base: $s2; --base twice: $s3"

extension_both the_repository_extension_version_reads_as_x_y_z "$macos/CameraExtension/VERSION" \
    "$("$extension_reader" "$macos/CameraExtension/VERSION" 2>/dev/null || echo '!refused')"
ok=0
[[ $by_cmake =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] && ok=1
report the_repository_extension_version_is_x_y_z $ok "cmake: $by_cmake"

status=0
value=$("$extension_reader" --inputs "$good" 2>/dev/null) || status=$?
ok=0
[[ $status == 0 && $value == "$digest" ]] && ok=1
report extension_version_inputs_prints_the_digest $ok "status $status, '$value'"

s1=0 s2=0 s3=0
"$extension_reader" >/dev/null 2>&1 || s1=$?
"$extension_reader" "$good" "$good" >/dev/null 2>&1 || s2=$?
"$extension_reader" --digest "$good" >/dev/null 2>&1 || s3=$?
ok=0
[[ $s1 == 64 && $s2 == 64 && $s3 == 64 ]] && ok=1
report extension_version_bad_usage_is_64 $ok "none: $s1; two: $s2; unknown option: $s3"

status=0
message=$("$extension_reader" "$tmp/versions/third" 2>&1 >/dev/null) || status=$?
ok=0
[[ $status == 1 && $message == *"$tmp/versions/third"* && $message != *$'\n'* ]] && ok=1
report extension_version_a_refusal_is_one_sentence_naming_the_file $ok "status $status: $message"

# ---- cases: the four version strings --------------------------------------

version_file table 'version = 2.5.0\ninputs = %s\nprofile-expires = %s\n' "$digest" "$expires"
table=$path
configure "$tmp/build/table-release" "$release_manifest" -DGARIM_RELEASE=ON -DGARIM_EXTENSION_VERSION_FILE="$table"
ok=0
[[ $status == 0 && $marketing/$build/$extension/$extension_build == 1.2.3/1.2.3/2.5.0/2.5.0 ]] && ok=1
report release_gives_the_extension_its_own_version_twice $ok "status $status, $marketing/$build/$extension/$extension_build"

configure "$tmp/build/table-development" "$release_manifest" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER=42 \
    -DGARIM_EXTENSION_VERSION_FILE="$table"
ok=0
[[ $status == 0 && $marketing/$build/$extension/$extension_build == 1.2.3/42/2.5.0/42 ]] && ok=1
report development_gives_the_extension_the_build_number $ok "status $status, $marketing/$build/$extension/$extension_build"

configure "$tmp/build/table-equal" "$release_manifest" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER=1.2.3 \
    -DGARIM_EXTENSION_VERSION_FILE="$table"
ok=0
[[ $status != 0 && $out == *'would read as a release'* ]] && ok=1
report development_refuses_the_workspace_version_as_build_number $ok "status $status"

configure "$tmp/build/table-equal-extension" "$release_manifest" -DGARIM_RELEASE=OFF -DGARIM_BUILD_NUMBER=2.5.0 \
    -DGARIM_EXTENSION_VERSION_FILE="$table"
ok=0
[[ $status != 0 && $out == *"would equal a release's"* ]] && ok=1
report development_refuses_the_extension_version_as_build_number $ok "status $status"

# ---- cases: build.sh ------------------------------------------------------

# Stand-ins that record their arguments, one per line, and do nothing else.
for program in cmake xcodebuild; do
    printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$@" >>"%s/%s.log"\n' "$tmp" "$program" >"$tmp/stubs/$program"
    chmod +x "$tmp/stubs/$program"
done
status=0
PATH="$tmp/stubs:$PATH" "$macos/scripts/build.sh" 7 >/dev/null 2>&1 || status=$?
release_off=0 number=0
: >>"$tmp/cmake.log"
while IFS= read -r line; do
    line=${line%$'\r'}
    [[ $line != -DGARIM_RELEASE=OFF ]] || release_off=1
    [[ $line != -DGARIM_BUILD_NUMBER=7 ]] || number=1
done <"$tmp/cmake.log"
ok=0
[[ $status == 0 && $release_off == 1 && $number == 1 ]] && ok=1
report build_sh_passes_release_off_explicitly $ok "status $status, release off $release_off, number $number"

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
