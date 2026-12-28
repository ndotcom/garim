#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints the digest of what goes into the camera extension, which
# CameraExtension/VERSION records as `inputs` (ADR-0019, amendment of
# 2026-12-16): when it changes, the extension's version must rise
# (scripts/tests/extension-version-test.sh; release.sh checks it again).
#
# The inputs, in this order, paths from the repository's root:
#   1. every Swift file CMake compiles into the extension, in CMake's order:
#      the list of `add_library(TestPicture STATIC` and then the list of
#      `add_executable(CameraExtension` in platform/macos/CMakeLists.txt, each
#      start line exactly once, read as extension-sources-test.sh reads it;
#   2. platform/macos/CameraExtension/Info.plist.in;
#   3. platform/macos/CameraExtension/CameraExtension.entitlements;
#   4. i18n/en/macos-extension.ftl;
#   5. platform/macos/scripts/usage-string.sh;
#   6. the lines of platform/macos/scripts/bundle-host.sh between its
#      markers `# extension-inputs: begin` and `# extension-inputs: end`
#      (the part that writes the usage text into the bundled extension),
#      and then ("== <path> (extension text)") every line of that script
#      that assigns extension_text, the variable holding that text (the
#      call of usage-string.sh that picks the fluent file and the message),
#      with its continuation lines (those after a line ending in \); at
#      least one such line must be there;
#   7. the lines of platform/macos/CMakeLists.txt between the same markers
#      (the identifiers, the Swift language mode, the TestPicture library
#      and the extension's target);
#   8. the line `deployment-target=<value>`, <value> being the one
#      -DCMAKE_OSX_DEPLOYMENT_TARGET= of scripts/release.sh, which every
#      such argument of scripts/build.sh must repeat;
#   9. assets/not-running/not-running.png, the "Garim is not running"
#      picture that bundle-host.sh's marked block copies into the bundled
#      extension: a binary file, so it enters as its SHA-256 alone.
# The digest is SHA-256 over: for each of inputs 1 to 7 a line "== <path>"
# ("== <path> (marked)" for 6 and 7) and then the input's lines, each with
# one trailing CR dropped and a LF added; then the line of input 8; then,
# last, the one line "== assets/not-running/not-running.png (sha256)
# <64 hex digits>" of input 9 (the hash field only, never the path the
# hashing tool prints, which differs by checkout). So a CRLF checkout gives
# the digest of an LF one, the digest does not depend on where the checkout
# is, and a file added to, removed from or moved in CMake's lists changes
# it. Each marker must stand once, alone on its line, begin before end.
#
# Rules on CMakeLists.txt, so that nothing outside the marked block changes
# the extension unseen. Whole-line comments (first non-blank character #)
# are skipped; every other line counts.
#   - Outside the block the words CameraExtension and TestPicture appear
#     only directly followed by / (a path given to another target; a Swift
#     file compiled into the extension is in the lists, inside the block)
#     or inside one of the exact mentions of OUTSIDE_MENTIONS below.
#   - Outside the block no CMAKE_XCODE_ATTRIBUTE_, no CMAKE_<...>FLAGS, no
#     CMAKE_OSX_, no add_compile_definitions and no add_compile_options
#     (a later set or append would change the block's settings or the
#     compiler's and linker's flags for every target), and no
#     CameraExtension/<name>.swift path (a source list kept in a variable
#     outside and used inside would add a source the digest never reads).
#   - Nowhere set_source_files_properties (it could change how an extension
#     source compiles from anywhere), and nowhere include( or
#     add_subdirectory( (a file pulled in is never read by the digest),
#     except the exact line include(Config/Version.cmake). The command
#     names are matched in any case, as CMake reads them.
#   - Inside the block, the tokens ending in .swift are exactly as many as
#     the two lists hold, so no other command there adds a source whose
#     text the digest would not read.
# Each violation fails with the line's number.
#
# A rule on bundle-host.sh, so that nothing after its marked block changes
# the bundled extension unseen: outside the block, on lines that are not
# whole-line comments, $embedded, ${embedded} and SystemExtensions (with or
# without a slash) appear only on the lines of BUNDLE_HOST_MENTIONS (leading
# blanks aside): the directory made for the extension and the copy that
# puts the built extension into it; and assets/not-running does not appear
# at all, so the picture enters only through the block.
#
# What the digest does not see, and what therefore needs the version raised
# by hand when it changes: the toolchain (compiler, SDK, linker); the lines
# of CMakeLists.txt before the block (cmake_minimum_required, project);
# Config/Version.cmake; release.sh's architecture, SDK root and other
# configuration flags; sign.sh's rewriting of the entitlements at signing;
# a target name held in a variable or built from pieces (set(t Camera)
# then ${t}Extension), which none of the rules above can read; a build
# step on another target that writes into the extension through
# $<TARGET_BUNDLE_DIR:CameraExtension>; a bracket comment followed by code
# on one line; a .swift path inside the block held in a generator
# expression; a line of bundle-host.sh that reaches the bundled extension
# by a path built without those words; and a line of bundle-host.sh that
# writes into the built extension before it is copied.
#
# usage: extension-inputs.sh <repository root>
# Exit 0 with the 64 lower-case hex digits and a newline on stdout and
# nothing else, and nothing on stderr from this script (the hashing tool
# may print warnings of its own); 1 with nothing on stdout and exactly one
# line "extension-inputs: <reason>" on stderr on a failed rule (a marker, a
# list or the deployment target wrong) or an input that is missing or
# cannot be read (checked before any file is read); 64
# with the usage line for bad usage. Needs bash 3.2 or later, grep and
# shasum (macOS) or sha256sum (Linux).
#
# A loop that may leave early (break, or fail, which exits) reads its file
# directly, never from a process writing into a pipe: a writer left behind
# would, where SIGPIPE is ignored, print "write error" lines on stderr.

set -euo pipefail

[[ $# -eq 1 ]] || { echo "usage: extension-inputs.sh <repository root>" >&2; exit 64; }
root=${1%/}
cmake_file=platform/macos/CMakeLists.txt
bundle_host=platform/macos/scripts/bundle-host.sh
release=platform/macos/scripts/release.sh
build=platform/macos/scripts/build.sh
not_running=assets/not-running/not-running.png
single_inputs=(platform/macos/CameraExtension/Info.plist.in
    platform/macos/CameraExtension/CameraExtension.entitlements
    i18n/en/macos-extension.ftl
    platform/macos/scripts/usage-string.sh)
begin_marker='# extension-inputs: begin'
end_marker='# extension-inputs: end'
targets='(CameraExtension|TestPicture)'
# The mentions of the extension's targets that CMakeLists.txt makes outside
# the block, each allowed as this exact text: the tool app embeds and
# depends on the extension and links the library; the host bundle's
# assembly takes the built extension; the library's tests.
OUTSIDE_MENTIONS=('XCODE_EMBED_PLUGINS CameraExtension'
    'add_dependencies(Garim CameraExtension)'
    '$<TARGET_BUNDLE_DIR:CameraExtension>'
    'add_dependencies(GarimHostBundle CameraExtension)'
    'target_link_libraries(Garim PRIVATE TestPicture)'
    'xctest_add_bundle(PictureTests TestPicture')

fail() { echo "extension-inputs: $*" >&2; exit 1; }

for f in "$cmake_file" "$bundle_host" "$release" "$build" "${single_inputs[@]}" "$not_running"; do
    [[ -f $root/$f && -r $root/$f ]] || fail "$f is missing or cannot be read"
done

# lines_of <file>: the file's lines, each with one trailing CR stripped; a
# last line without a newline is kept. Only for readers that read to the
# end (the hashing tool, grep -o).
lines_of() {
    local line
    while IFS= read -r line || [[ -n $line ]]; do
        printf '%s\n' "${line%$'\r'}"
    done <"$1"
}

# block <path> inside|outside: the lines between the markers, or every
# other line (the markers left out); fails unless each marker stands once,
# begin before end.
block() {
    local line begins=0 ends=0 state=before
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if [[ $line == "$begin_marker" ]]; then
            begins=$((begins + 1))
            [[ $state != before ]] || state=inside
        elif [[ $line == "$end_marker" ]]; then
            ends=$((ends + 1))
            [[ $state != inside ]] || state=after
        elif [[ $state == inside ]]; then
            [[ $2 != inside ]] || printf '%s\n' "$line"
        else
            [[ $2 != outside ]] || printf '%s\n' "$line"
        fi
    done <"$root/$1"
    [[ $begins -eq 1 && $ends -eq 1 && $state == after ]] ||
        fail "$1: '$begin_marker' ($begins) and then '$end_marker' ($ends) must each stand once, in that order"
}

# listed <start line>: the Swift files of the CMake list that starts with
# that exact line, one repository path per line, in CMake's order.
listed() {
    local start=$1 line token found=0 closed=0 count=0 starts=0
    local tokens=()
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        [[ $line != "$start" ]] || starts=$((starts + 1))
    done <"$root/$cmake_file"
    [[ $starts -eq 1 ]] || fail "$cmake_file: '$start' appears $starts times, wanted once"
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if ((!found)); then
            [[ $line != "$start" ]] || found=1
            continue
        fi
        tokens=()
        read -r -a tokens <<<"$line" || true
        if [[ $line == *')'* ]]; then
            closed=1
            if ((${#tokens[@]})); then tokens[${#tokens[@]} - 1]=${tokens[${#tokens[@]} - 1]%)}; fi
        fi
        for token in ${tokens[@]+"${tokens[@]}"}; do
            [[ -n $token ]] || continue
            [[ $token =~ ^CameraExtension/[A-Za-z0-9_]+\.swift$ ]] ||
                fail "$cmake_file: '$token' in the list of '$start' is not a CameraExtension/*.swift path"
            [[ -f $root/platform/macos/$token ]] || fail "$cmake_file: $token is listed but does not exist"
            [[ -r $root/platform/macos/$token ]] || fail "$cmake_file: $token is listed but cannot be read"
            echo "platform/macos/$token"
            count=$((count + 1))
        done
        ((!closed)) || break
    done <"$root/$cmake_file"
    ((closed)) || fail "$cmake_file: the list of '$start' is not closed"
    ((count)) || fail "$cmake_file: the list of '$start' is empty"
}

# The lines of bundle-host.sh outside its block that may name the bundled
# extension's place, as the script holds them.
# shellcheck disable=SC2016 # the script's text, never expanded
BUNDLE_HOST_MENTIONS=('mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Library/SystemExtensions" '"\\"
    'ditto "$extension" "$contents/Library/SystemExtensions/$(basename "$extension")"')

# check_bundle_host_rules: the rule on bundle-host.sh of the header.
check_bundle_host_rules() {
    local line number=0 state=before stripped mention allowed
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        number=$((number + 1))
        if [[ $line == "$begin_marker" || $line == "$end_marker" ]]; then
            [[ $state == before ]] && state=inside || state=after
            continue
        fi
        [[ $state != inside && ! $line =~ ^[[:space:]]*# ]] || continue
        stripped=${line#"${line%%[![:space:]]*}"}
        [[ $line != *assets/not-running* ]] ||
            fail "$bundle_host:$number: the not-running picture is named outside the marked block: $stripped"
        # shellcheck disable=SC2016 # the literal text, never expanded
        [[ $line == *'$embedded'* || $line == *'${embedded'* || $line == *SystemExtensions* ]] || continue
        allowed=0
        for mention in "${BUNDLE_HOST_MENTIONS[@]}"; do [[ $stripped != "$mention" ]] || allowed=1; done
        ((allowed)) ||
            fail "$bundle_host:$number: the bundled extension is named outside the marked block: $stripped"
    done <"$root/$bundle_host"
}

# extension_text_lines: the lines of bundle-host.sh that assign
# extension_text, with their continuation lines; fails when there is none.
extension_text_lines() {
    local line continued=0 count=0
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        if ((continued)) || [[ $line =~ ^[[:space:]]*extension_text= ]]; then
            printf '%s\n' "$line"
            count=$((count + 1))
            continued=0
            [[ $line != *\\ ]] || continued=1
        fi
    done <"$root/$bundle_host"
    ((count)) || fail "$bundle_host: no line assigns extension_text, the extension's usage text"
}

# check_cmake_rules: the rules on CMakeLists.txt of the header.
check_cmake_rules() {
    local line number=0 state=before rest mention swift=0 listed word
    local words=()
    local pulled_in='(^|[^A-Za-z0-9_])([Ii][Nn][Cc][Ll][Uu][Dd][Ee]|[Aa][Dd][Dd]_[Ss][Uu][Bb][Dd][Ii][Rr][Ee][Cc][Tt][Oo][Rr][Yy])[[:space:]]*\('

    block "$cmake_file" outside >/dev/null
    while IFS= read -r line || [[ -n $line ]]; do
        line=${line%$'\r'}
        number=$((number + 1))
        if [[ $line == "$begin_marker" || $line == "$end_marker" ]]; then
            [[ $state == before ]] && state=inside || state=after
            continue
        fi
        [[ ! $line =~ ^[[:space:]]*# ]] || continue
        [[ $line != *set_source_files_properties* ]] ||
            fail "$cmake_file:$number: set_source_files_properties is not allowed (it could change how an extension source compiles)"
        [[ $line == 'include(Config/Version.cmake)' || ! $line =~ $pulled_in ]] ||
            fail "$cmake_file:$number: include( and add_subdirectory( are not allowed (the digest never reads a file pulled in)"
        if [[ $state == inside ]]; then
            words=()
            read -r -a words <<<"${line//[()\"]/ }" || true
            for word in ${words[@]+"${words[@]}"}; do [[ $word != *.swift ]] || swift=$((swift + 1)); done
            continue
        fi
        [[ $line != *CMAKE_XCODE_ATTRIBUTE_* ]] ||
            fail "$cmake_file:$number: CMAKE_XCODE_ATTRIBUTE_ outside the marked block would override the extension's setting"
        [[ ! $line =~ CMAKE_[A-Za-z_]*FLAGS|CMAKE_OSX_|add_compile_definitions|add_compile_options ]] ||
            fail "$cmake_file:$number: ${BASH_REMATCH[0]} outside the marked block would change how the extension is built"
        rest=$line
        for mention in "${OUTSIDE_MENTIONS[@]}"; do rest=${rest//"$mention"/ }; done
        [[ ! $rest =~ (^|[^A-Za-z0-9_])$targets([^A-Za-z0-9_/]|$) ]] ||
            fail "$cmake_file:$number: ${BASH_REMATCH[2]} outside the marked block, other than as a path or an allowed mention: $line"
        [[ ! $line =~ CameraExtension/[^[:space:]\)\"]*\.swift ]] ||
            fail "$cmake_file:$number: ${BASH_REMATCH[0]} outside the marked block: a source the digest would not read"
    done <"$root/$cmake_file"
    listed=$(grep -c . <<<"$sources")
    [[ $swift -eq $listed ]] ||
        fail "$cmake_file: the marked block names $swift .swift files, the two lists $listed: a source outside the lists"
}

# deployment_targets <path>: every value of -DCMAKE_OSX_DEPLOYMENT_TARGET= in
# the file, one per line.
deployment_targets() {
    local hit
    while IFS= read -r hit; do
        [[ -z $hit ]] || echo "${hit#-DCMAKE_OSX_DEPLOYMENT_TARGET=}"
    done < <(lines_of "$root/$1" | grep -oE -- '-DCMAKE_OSX_DEPLOYMENT_TARGET=[^[:space:]\\]*' || true)
}

deployment_target() {
    local values values_build value count=0
    values=$(deployment_targets "$release")
    while IFS= read -r value; do [[ -z $value ]] || count=$((count + 1)); done <<<"$values"
    [[ $count -eq 1 && -n $values ]] ||
        fail "$release: -DCMAKE_OSX_DEPLOYMENT_TARGET= must appear exactly once with a value, found $count"
    values_build=$(deployment_targets "$build")
    count=0
    while IFS= read -r value; do
        [[ -n $value ]] || continue
        count=$((count + 1))
        [[ $value == "$values" ]] || fail "$build: -DCMAKE_OSX_DEPLOYMENT_TARGET=$value is not release.sh's $values"
    done <<<"$values_build"
    ((count)) || fail "$build: no -DCMAKE_OSX_DEPLOYMENT_TARGET=, wanted release.sh's $values"
    echo "$values"
}

# Everything is checked before the first byte is hashed.
block "$bundle_host" inside >/dev/null
check_bundle_host_rules
extension_text_lines >/dev/null
sources=$(listed 'add_library(TestPicture STATIC')
sources+=$'\n'$(listed 'add_executable(CameraExtension')
check_cmake_rules
target=$(deployment_target)

# sha256 [file]: the SHA-256 of the file, or of standard input, as the
# hashing tool prints it (the hash, then more).
sha256() {
    if command -v shasum >/dev/null; then
        shasum -a 256 "$@"
    elif command -v sha256sum >/dev/null; then
        sha256sum "$@"
    else
        fail "neither shasum nor sha256sum is available"
    fi
}

picture=$(sha256 "$root/$not_running")
picture=${picture%% *}
[[ $picture =~ ^[0-9a-f]{64}$ ]] || fail "the hash of $not_running could not be computed"

stream() {
    local f
    while IFS= read -r f; do
        printf '== %s\n' "$f"
        lines_of "$root/$f"
    done <<<"$sources"
    for f in "${single_inputs[@]}"; do
        printf '== %s\n' "$f"
        lines_of "$root/$f"
    done
    printf '== %s (marked)\n' "$bundle_host"
    block "$bundle_host" inside
    printf '== %s (extension text)\n' "$bundle_host"
    extension_text_lines
    printf '== %s (marked)\n' "$cmake_file"
    block "$cmake_file" inside
    printf 'deployment-target=%s\n' "$target"
    printf '== %s (sha256) %s\n' "$not_running" "$picture"
}

hashed=$(stream | sha256)
digest=${hashed%% *}
[[ $digest =~ ^[0-9a-f]{64}$ ]] || fail "the digest could not be computed"
echo "$digest"
