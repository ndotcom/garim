#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Checks an assembled host bundle Garim.app against ADR-0019's layout
# ("Confirmation"). Rules, by the id each violation line carries:
#
#   layout        Garim.app holds only Contents; every path's name is plain
#                 (see SAFE_NAME); no symbolic link; every file readable and
#                 every directory readable and searchable; Contents/MacOS
#                 holds only the
#                 executable CFBundleExecutable names, a regular Mach-O file;
#                 Contents/Frameworks/libonnxruntime.dylib is a Mach-O file;
#                 exactly one *.systemextension in the whole bundle, directly
#                 in Contents/Library/SystemExtensions, with the identifier
#                 me.netwalk.garim.camera-extension and its CFBundleExecutable
#                 a regular Mach-O file in its Contents/MacOS;
#                 Contents/Frameworks holds only the runtime library and the
#                 files an accepted @rpath dependency names; no library
#                 (Mach-O type DYLIB or BUNDLE, or a name ending in .dylib or
#                 .so) outside Contents/Frameworks;
#                 Contents/Resources/Garim.icns, the app icon, not empty
#   agent         Contents/Library holds exactly SystemExtensions and
#                 LaunchAgents; LaunchAgents holds exactly
#                 me.netwalk.garim.camera-start.plist, a regular file that
#                 lints, with exactly the keys of AGENT_KEYS (any other key,
#                 KeepAlive or ThrottleInterval among them, fails), each in
#                 the agent's one form: its Label, BundleProgram
#                 Contents/MacOS/<CFBundleExecutable>, ProgramArguments
#                 <CFBundleExecutable> --started-by-camera, LaunchEvents one
#                 notifyd stream with one entry whose one Notification is
#                 the camera extension's, RunAtLoad false,
#                 LimitLoadToSessionType Aqua, ProcessType Interactive
#   runtime-once  no other file has the runtime library's SHA-256 or a name
#                 starting with libonnxruntime in any case (the extension
#                 included)
#   model-once    for each model of MODELS (yunet, face_landmarks_detector,
#                 selfie_segmenter_landscape, selfie_multiclass):
#                 its models/MANIFEST.toml entry names a file and a SHA-256
#                 (a missing or unusable entry fails), the file is at
#                 Contents/Resources/models/<model>/<file> with that SHA-256,
#                 and no other file has that hash; no other *.onnx in any case
#   plist         the host's plist parses; identifier me.netwalk.garim;
#                 executable Garim; LSMinimumSystemVersion a version without
#                 leading zeros; CFBundleVersion one to three integers
#                 separated by periods; the host's and each extension's plist
#                 parse and hold no unexpanded $(. Each extension's
#                 CFBundleVersion is one to three integers separated by
#                 periods, and: in a development bundle the host's; in a
#                 release bundle (the host's CFBundleVersion is its
#                 CFBundleShortVersionString) the extension's own version
#                 with --extension-version, and not compared (a note) without;
#                 the host's LSApplicationCategoryType is public.app-category.video
#                 and its NSHumanReadableCopyright not empty; its
#                 CFBundleIconFile is Garim
#   version       with --workspace-manifest: the host's
#                 CFBundleShortVersionString is the workspace version
#                 (scripts/workspace-version.sh), with --release also its
#                 CFBundleVersion. With --extension-version: each extension's
#                 CFBundleShortVersionString is the extension's own version
#                 (scripts/extension-version.sh), with --release also its
#                 CFBundleVersion; without, not compared (a note). An
#                 extension's strings are never the workspace version's
#                 business (ADR-0019, amendment of 2026-12-16).
#   usage         the host's plist's only *UsageDescription key is
#                 NSCameraUsageDescription, not empty; Contents/Resources
#                 holds one <tag>.lproj per directory of the repository's
#                 i18n when --i18n is given (languages.sh lists them; without
#                 --i18n, a note), always en.lproj, and no InfoPlist.*;
#                 each .lproj holds only InfoPlist.strings, a regular file
#                 that lints and is the one line bundle-host.sh writes, its
#                 value not empty; the plist's value is the en one; the
#                 extension's NSSystemExtensionUsageDescription is not
#                 empty and, with --i18n, is the text usage-string.sh reads
#                 from <dir>/en/macos-extension.ftl
#   arch          every file lipo reads is arm64 only and a thin Mach-O file
#                 (it begins cf fa ed fe; a universal file fails, also with
#                 one slice)
#   minimum       no slice of a Mach-O file needs a macOS above the plist's
#                 (minimum-unreadable: a slice whose minimum cannot be read)
#   dependencies  see rule_dependencies
#   not-the-tool  the host executable does not load libswiftCore
#   licences      every file of LICENCES under Contents/Resources/licenses/, not empty;
#                 models/<model>/NOTICE likewise for each model of MODELS
#                 whose <the manifest's directory>/<model>/NOTICE is a file;
#                 THIRD_PARTY_LICENSES.html (see rule_page) and SOURCE.txt (see
#                 rule_source), each checked when present and required with
#                 --release
#   developer-team the host's plist's GarimDeveloperTeam, when present, is one
#                 string of ten characters A-Z and 0-9 (its XML form exactly
#                 the five lines plutil prints for it); with
#                 --developer-team required it must be present. An installed
#                 Garim builds the requirement an update must satisfy from it
#                 (ADR-0029). The value is never printed.
#   attributes    no file, directory or link of the bundle (the bundle
#                 included) carries com.apple.quarantine or
#                 com.apple.metadata:kMDItemWhereFroms (a downloaded file's
#                 marks); only names are read, never a value
#   not-running   each extension holds Contents/Resources/not-running.png,
#                 the "Garim is not running" picture (ADR-0012 rule 1), a
#                 regular file (not a link) whose first 26 bytes are the PNG
#                 signature and a header of width 1280, height 720, bit
#                 depth 8 and colour type 2 or 6 (8-bit RGB or RGBA); with
#                 --not-running, byte-equal to that file (the repository's
#                 assets/not-running/not-running.png); and, while an
#                 extension holds the picture, Contents/Resources/licenses/
#                 assets/icons/LICENSE (Lucide's, for the picture's
#                 camera-off glyph, Lucide's icon `video-off`) and
#                 THIRD_PARTY.md, not empty
#
# usage: check-bundle.sh <Garim.app> --manifest <models/MANIFEST.toml>
#            [--workspace-manifest <Cargo.toml>] [--extension-version <CameraExtension/VERSION>]
#            [--i18n <the repository's i18n>] [--release] [--minimum report]
#            [--developer-team required] [--not-running <png>]
# --release requires --workspace-manifest and --extension-version.
# A model's NOTICE is required when the manifest's directory holds <model>/NOTICE.
#
# Every rule runs, also when a file cannot be read; each violation is one
# line "check-bundle: <rule>: <detail>" on stdout, paths relative to the
# bundle. Lines "check-bundle: note: ..." inform and never fail.
# Exit 0 when every rule holds, 1 when one does not, 64 for bad usage.
# The script only reads: it runs nothing of the bundle and changes nothing.
# Tools: plutil, lipo, otool, od, shasum, find, awk, grep, xattr (macOS and its
# command-line tools); with --workspace-manifest also workspace-version.sh,
# with --extension-version extension-version.sh, and with --i18n usage-string.sh (iconv, tr, head, wc) and
# languages.sh (sort), all beside this script. Tests: scripts/tests/check-bundle-layout-test.sh,
# check-bundle-identity-test.sh and check-bundle-contents-test.sh. Written for the bash
# 3.2 that macOS ships.

set -euo pipefail

# The licence files ADR-0019's bundle carries, under
# Contents/Resources/licenses/, beside THIRD_PARTY_LICENSES.html and
# SOURCE.txt, which are inputs of the assembly and checked by their own
# rules below. The assets/ paths are what scripts/package_asset_licences.sh
# copies. The list is fixed on purpose, so the check fails when the copier
# loses a file; the test every_packaged_asset_licence_is_checked fails when
# the copier delivers a file under assets/ that this list does not name
# (models are covered by MODELS). Each model of MODELS
# travels with its LICENSE and MODEL_CARD.md (CLAUDE.md's models/ layout),
# and with its NOTICE when <the manifest's directory>/<model>/NOTICE is a
# file (rule_licences).
# The models the bundle carries, by their manifest names, each at
# Contents/Resources/models/<name>/. A fixed list rather than every entry of
# the manifest: an entry can exist before the slice that first loads its
# model packages it (ADR-0019's amendment of 2026-12-05).
MODELS=(yunet face_landmarks_detector selfie_segmenter_landscape selfie_multiclass)
LICENCES=(
    LICENSE
    THIRD_PARTY.md
    assets/fonts/pretendard/OFL.txt
    assets/covers/emoji/LICENSE
    assets/covers/emoji/LICENSE-2.0.txt
    assets/covers/health-mask/LICENSE
    assets/covers/health-mask/LICENSE-2.0.txt
    assets/icons/LICENSE
    onnxruntime/LICENSE
    onnxruntime/ThirdPartyNotices.txt
)
for bundled in "${MODELS[@]}"; do LICENCES+=("models/$bundled/LICENSE" "models/$bundled/MODEL_CARD.md"); done
# The licence page cargo-about renders from about.hbs; a page that does not
# carry this sentence of the template is some other file.
PAGE=THIRD_PARTY_LICENSES.html
PAGE_MARK='This page lists the licenses of the projects used in Garim.'
# Where Garim's own source for this build is (GPL-3.0 section 6): SOURCE.txt
# names this repository and the tag or commit the bundle was built from.
REPOSITORY_URL=https://github.com/ndotcom/garim
APP_ID=me.netwalk.garim
EXTENSION_ID=me.netwalk.garim.camera-extension
EXECUTABLE=Garim
# The launch agent (ADR-0012 item 2): HostApp/me.netwalk.garim.camera-start.plist,
# whose keys are exactly these. The notification's name is the camera
# extension's StartSignal.name and the argument garim-vcam's
# STARTED_BY_CAMERA_ARGUMENT.
AGENT_LABEL=me.netwalk.garim.camera-start
AGENT_FILE=$AGENT_LABEL.plist
AGENT_KEYS=(Label BundleProgram ProgramArguments LaunchEvents RunAtLoad LimitLoadToSessionType ProcessType)
START_NOTIFICATION=me.netwalk.garim.camera-reader-started
STARTED_BY_CAMERA=--started-by-camera
# Names a bundle path may use. Anything else (a backslash, a newline, a
# control character) fails `layout`: the bundle's own names never need it,
# and a tool that prints or escapes such a name differently cannot then hide
# a file from a rule. A component that starts or ends with a space fails too.
SAFE_NAME='^[A-Za-z0-9._+/ -]*$'
VERSION='^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){1,2}$'
BUILD_NUMBER='^[0-9]+(\.[0-9]+){0,2}$'
scripts=$(cd "$(dirname "$0")" && pwd)

usage() {
    echo "usage: $0 <Garim.app> --manifest <models/MANIFEST.toml> [--workspace-manifest <Cargo.toml>] [--extension-version <CameraExtension/VERSION>] [--i18n <dir>] [--release] [--minimum report] [--developer-team required] [--not-running <png>]" >&2
    exit 64
}

app="" manifest="" workspace_manifest="" extension_file="" i18n="" release=0 minimum_mode=enforce developer_team_required=0
not_running=""
while [[ $# -gt 0 ]]; do
    case $1 in
    --manifest)
        [[ $# -ge 2 ]] || usage
        manifest=$2
        shift 2
        ;;
    --workspace-manifest)
        [[ $# -ge 2 ]] || usage
        workspace_manifest=$2
        shift 2
        ;;
    # The camera extension's own VERSION file.
    --extension-version)
        [[ $# -ge 2 ]] || usage
        extension_file=$2
        shift 2
        ;;
    # The repository's i18n directory, whose en/macos-extension.ftl holds
    # the extension's usage text.
    --i18n)
        [[ $# -ge 2 ]] || usage
        i18n=$2
        shift 2
        ;;
    # A release bundle: CFBundleVersion is the version string itself
    # (Config/Version.cmake with GARIM_RELEASE ON).
    --release)
        release=1
        shift
        ;;
    # Reports, instead of failing on, a library built for a newer macOS
    # than the plist declares; for the time between pinning such a library
    # and raising the declared minimum.
    --minimum)
        [[ $# -ge 2 && $2 == report ]] || usage
        minimum_mode=report
        shift 2
        ;;
    # A bundle that must name its developer team: the release script's,
    # which writes the entry before it checks the bundle (ADR-0029).
    --developer-team)
        [[ $# -ge 2 && $2 == required ]] || usage
        developer_team_required=1
        shift 2
        ;;
    # The picture the extension must carry byte for byte: the repository's
    # assets/not-running/not-running.png.
    --not-running)
        [[ $# -ge 2 ]] || usage
        not_running=$2
        shift 2
        ;;
    -*) usage ;;
    *)
        [[ -z $app ]] || usage
        app=$1
        while [[ $app == */ && $app != / ]]; do app=${app%/}; done
        shift
        ;;
    esac
done
[[ -n $app && -d $app ]] || usage
[[ -n $manifest && -f $manifest ]] || usage
[[ -z $workspace_manifest || -f $workspace_manifest ]] || usage
[[ -z $extension_file || -f $extension_file ]] || usage
[[ -z $i18n || -d $i18n ]] || usage
[[ -z $not_running || -f $not_running ]] || usage
# A release check compares with the workspace version and reports nothing
# it would otherwise fail on.
((release == 0)) || [[ -n $workspace_manifest && -n $extension_file && $minimum_mode == enforce ]] || usage

contents=$app/Contents
runtime=$contents/Frameworks/libonnxruntime.dylib
failed=0

fail() {
    echo "check-bundle: $1: $2"
    failed=1
}
note() { echo "check-bundle: note: $*"; }
# A path relative to the bundle, escaped when its name is not plain so that
# every message stays on one line.
rel() {
    local r=${1#"$app"/}
    if [[ $r =~ $SAFE_NAME ]]; then printf '%s' "$r"; else printf '%q' "$r"; fi
}
plist_value() { plutil -extract "$2" raw -o - "$1" 2>/dev/null || true; }
plist_parses() { [[ -f $1 ]] && plutil -lint -s "$1" >/dev/null 2>&1; }

# ---- the inventory, read once ------------------------------------------------
# Every path, null-delimited so that no name can split or hide an entry:
# FILES (regular files) with HASHES (SHA-256, empty when unreadable), and
# MACHOS (the files lipo can read) with their ARCHS. A directory that cannot
# be read and searched would hide what it holds, and so would a find that
# fails: find's failure arrives as an empty entry, which no real path is.
FILES=() HASHES=() MACHOS=() ARCHS=()
while IFS= read -r -d '' path; do
    if [[ -z $path ]]; then
        fail layout "the bundle could not be walked completely"
        continue
    fi
    name=${path#"$app"}
    if [[ ! $name =~ $SAFE_NAME || $name/ == *'/ '* || $name/ == *' /'* ]]; then
        fail layout "$(rel "$path"): a name outside [A-Za-z0-9._+/ -], or a part that starts or ends with a space"
    fi
    if [[ -L $path ]]; then
        # The host canonicalises its own path, so a linked executable or
        # resource that passes every other rule would fail at run time.
        fail layout "symbolic link: $(rel "$path")"
        continue
    fi
    if [[ ${path%/*} == "$app" && $path != "$contents" ]]; then
        fail layout "$(rel "$path"): Garim.app holds only Contents"
    fi
    if [[ -d $path && (! -r $path || ! -x $path) ]]; then
        fail layout "$(rel "$path"): a directory that cannot be read and searched"
    fi
    [[ -f $path ]] || continue
    hash=""
    if [[ -r $path ]]; then hash=$(shasum -a 256 <"$path" 2>/dev/null | cut -c1-64 || true); fi
    [[ -n $hash ]] || fail layout "$(rel "$path") cannot be read"
    FILES+=("$path")
    HASHES+=("$hash")
    if archs=$(lipo -archs "$path" 2>/dev/null); then
        MACHOS+=("$path")
        ARCHS+=("$archs")
    fi
done < <(find "$app" -mindepth 1 -print0 2>/dev/null || printf '\0')

host_plist=$contents/Info.plist
host_executable=$contents/MacOS/$(plist_value "$host_plist" CFBundleExecutable)

is_macho() {
    local m
    for m in ${MACHOS[@]+"${MACHOS[@]}"}; do [[ $m != "$1" ]] || return 0; done
    return 1
}
hash_of() {
    local i
    for ((i = 0; i < ${#FILES[@]}; i++)); do
        [[ ${FILES[i]} != "$1" ]] || { echo "${HASHES[i]}"; return; }
    done
}
# each_with_hash <hash> <function> [arguments...]: calls <function> <path>
# [arguments...] for every file with that SHA-256.
each_with_hash() {
    local i
    for ((i = 0; i < ${#FILES[@]}; i++)); do
        [[ -z $1 || ${HASHES[i]} != "$1" ]] || "$2" "${FILES[i]}" "${@:3}"
    done
}
# each_named <find arguments...>: the bundle's paths find selects,
# null-delimited (callers read them with read -d '').
each_named() { find "$app" -mindepth 1 "$@" -print0 2>/dev/null || true; }

# ---- rules -------------------------------------------------------------------

EXTENSIONS=()
rule_layout() {
    local entries=() entry path
    while IFS= read -r -d '' entry; do entries+=("$entry"); done < <(find "$contents/MacOS" -mindepth 1 -maxdepth 1 -print0 2>/dev/null)
    if [[ ${#entries[@]} -ne 1 || ${entries[0]} != "$host_executable" ]]; then
        fail layout "Contents/MacOS must hold exactly the file CFBundleExecutable names; it holds ${#entries[@]} entries"
    fi
    if [[ ! -f $host_executable || -L $host_executable ]] || ! is_macho "$host_executable"; then
        fail layout "the executable $(rel "$host_executable") is not a regular Mach-O file"
    fi
    is_macho "$runtime" || fail layout "Contents/Frameworks/libonnxruntime.dylib is missing or not a Mach-O file"
    [[ -f $contents/Resources/Garim.icns && -s $contents/Resources/Garim.icns ]] ||
        fail layout "Contents/Resources/Garim.icns is missing or empty"
    while IFS= read -r -d '' path; do
        if [[ $(dirname "$path") == "$contents/Library/SystemExtensions" ]]; then
            EXTENSIONS+=("$path")
        else
            fail layout "$(rel "$path"): a system extension outside Contents/Library/SystemExtensions"
        fi
    done < <(each_named -name '*.systemextension')
    [[ ${#EXTENSIONS[@]} -eq 1 ]] ||
        fail layout "Contents/Library/SystemExtensions holds ${#EXTENSIONS[@]} *.systemextension, not 1"
    for path in ${EXTENSIONS[@]+"${EXTENSIONS[@]}"}; do layout_of_extension "$path"; done
}

layout_of_extension() {
    local plist=$1/Contents/Info.plist executable
    [[ $(plist_value "$plist" CFBundleIdentifier) == "$EXTENSION_ID" ]] ||
        fail layout "$(rel "$1")'s CFBundleIdentifier is not $EXTENSION_ID"
    executable=$1/Contents/MacOS/$(plist_value "$plist" CFBundleExecutable)
    if [[ $executable == */ || ! -f $executable || -L $executable ]] || ! is_macho "$executable"; then
        fail layout "$(rel "$1") has no regular Mach-O executable named by its CFBundleExecutable"
    fi
}

# The launch agent that starts Garim when a reader opens Garim Camera
# (ADR-0012 item 2). Each value is compared in the XML form plutil prints
# for it, so another type, a second argument, a second event stream, entry
# or key under the event fails, and every key outside AGENT_KEYS is refused,
# not only the ones the agent must never have (KeepAlive, StandardErrorPath,
# EnvironmentVariables).
rule_agent() {
    local entries=() entry plist=$contents/Library/LaunchAgents/$AGENT_FILE executable key keys
    while IFS= read -r -d '' entry; do entries+=("$(basename "$entry")"); done < <(find "$contents/Library" \
        -mindepth 1 -maxdepth 1 -print0 2>/dev/null)
    # Name by name: a name may hold a space, so the list is not joined.
    if [[ ${#entries[@]} -ne 2 ]] || ! { [[ ${entries[0]} == SystemExtensions && ${entries[1]} == LaunchAgents ]] ||
        [[ ${entries[0]} == LaunchAgents && ${entries[1]} == SystemExtensions ]]; }; then
        fail agent "Contents/Library must hold exactly SystemExtensions and LaunchAgents; it holds ${#entries[@]} entries"
    fi
    entries=()
    while IFS= read -r -d '' entry; do entries+=("$(basename "$entry")"); done < <(find "$contents/Library/LaunchAgents" \
        -mindepth 1 -maxdepth 1 -print0 2>/dev/null)
    if [[ ${#entries[@]} -ne 1 || ${entries[0]} != "$AGENT_FILE" || ! -f $plist || -L $plist ]]; then
        fail agent "Contents/Library/LaunchAgents must hold exactly $AGENT_FILE, a regular file; it holds ${#entries[@]} entries"
    fi
    [[ -f $plist && ! -L $plist ]] || return 0
    if ! plist_parses "$plist"; then
        fail agent "$(rel "$plist") does not pass plutil -lint"
        return 0
    fi
    keys=$(top_level_keys "$plist")
    while IFS= read -r key; do
        [[ -z $key ]] || is_agent_key "$key" || fail agent "it holds the key $key, which the agent does not have"
    done <<<"$keys"
    for key in "${AGENT_KEYS[@]}"; do
        grep -qxF -- "$key" <<<"$keys" || fail agent "it lacks the key $key"
    done
    executable=$(plist_value "$host_plist" CFBundleExecutable)
    agent_value "$plist" Label "<string>$AGENT_LABEL</string>" "$AGENT_LABEL"
    agent_value "$plist" BundleProgram "<string>Contents/MacOS/$executable</string>" "Contents/MacOS/$executable"
    agent_value "$plist" ProgramArguments \
        $'<array>\n\t<string>'"$executable"$'</string>\n\t<string>'"$STARTED_BY_CAMERA"$'</string>\n</array>' \
        "$executable $STARTED_BY_CAMERA"
    agent_value "$plist" LaunchEvents "$(agent_events)" "the one notification $START_NOTIFICATION"
    agent_value "$plist" RunAtLoad '<false/>' false
    agent_value "$plist" LimitLoadToSessionType '<string>Aqua</string>' Aqua
    agent_value "$plist" ProcessType '<string>Interactive</string>' Interactive
}

# agent_events: LaunchEvents in plutil's XML form: one stream, one entry,
# one Notification.
agent_events() {
    printf '%s\n' '<dict>' $'\t<key>com.apple.notifyd.matching</key>' $'\t<dict>' \
        $'\t\t<key>camera-reader-started</key>' $'\t\t<dict>' $'\t\t\t<key>Notification</key>' \
        $'\t\t\t<string>'"$START_NOTIFICATION"'</string>' $'\t\t</dict>' $'\t</dict>' '</dict>'
}

# top_level_keys <plist>: the keys of the plist's top dictionary, one per
# line, as plutil's XML form spells them (one element per line).
top_level_keys() {
    plutil -convert xml1 -o - "$1" 2>/dev/null | awk '
        { line = $0; gsub(/^[ \t]+|[ \t]+$/, "", line) }
        line == "<dict>" || line == "<array>" { depth++; next }
        line == "</dict>" || line == "</array>" { depth--; next }
        depth == 1 && line ~ /^<key>.*<\/key>$/ { sub(/^<key>/, "", line); sub(/<\/key>$/, "", line); print line }' || true
}

is_agent_key() {
    local key
    for key in "${AGENT_KEYS[@]}"; do [[ $key != "$1" ]] || return 0; done
    return 1
}

# agent_value <plist> <key> <the value's XML form> <the value in words>: a
# missing key is reported by rule_agent's key list, not here.
agent_value() {
    local xml
    xml=$(plutil -extract "$2" xml1 -o - "$1" 2>/dev/null) || return 0
    xml=${xml#*'<plist version="1.0">'$'\n'}
    xml=${xml%$'\n</plist>'}
    [[ $xml == "$3" ]] || fail agent "its $2 is not $4"
}

# ADR-0019: the runtime library exists once, in Contents/Frameworks, and
# nowhere else in the bundle (the extension included), by content or name.
rule_runtime_once() {
    local path
    each_with_hash "$(hash_of "$runtime")" runtime_copy
    while IFS= read -r -d '' path; do
        [[ $path == "$runtime" ]] || fail runtime-once "$(rel "$path") is named like the runtime library"
    done < <(each_named -iname 'libonnxruntime*')
}
# shellcheck disable=SC2317 # called by name through each_with_hash
runtime_copy() { [[ $1 == "$runtime" ]] || fail runtime-once "$(rel "$1") has the runtime library's SHA-256"; }

# manifest_entry <name> <key>: the value of <key> in the manifest's entry
# <name>, read as crates/garim-app/src/install.rs reads it: lines without
# their carriage return, the first line starting with <key> after
# `name = "<name>"` and before the next [[model]] (a commented line starts
# with # and is never it).
manifest_entry() {
    awk -v name="\"$1\"" -v key="$2" '
        function trim(s) { gsub(/^[ \t]+|[ \t]+$/, "", s); return s }
        { sub(/\r$/, "") }
        inside && trim($0) == "[[model]]" { exit }
        inside && index(trim($0), key) == 1 { split($0, part, "\""); print part[2]; exit }
        !inside { n = split($0, kv, "="); if (n == 2 && trim(kv[1]) == "name" && trim(kv[2]) == name) inside = 1 }
    ' "$manifest"
}

rule_model_once() {
    local model file hash place places=() path
    for model in "${MODELS[@]}"; do
        file=$(manifest_entry "$model" file)
        hash=$(manifest_entry "$model" sha256)
        if [[ ! $hash =~ ^[0-9a-f]{64}$ || ! $file =~ ^[A-Za-z0-9._-]+$ ]]; then
            fail model-once "the manifest's $model entry has no usable file and sha256"
            continue
        fi
        place=$contents/Resources/models/$model/$file
        places+=("$place")
        if [[ ! -f $place ]]; then
            fail model-once "no $(rel "$place")"
        elif [[ $(hash_of "$place") != "$hash" ]]; then
            fail model-once "$(rel "$place") does not have the manifest's SHA-256"
        fi
        each_with_hash "$hash" model_copy "$place" "$model"
    done
    # Once, after every model, so that one model's file is not taken for a
    # stray .onnx beside another's.
    while IFS= read -r -d '' path; do
        for place in ${places[@]+"${places[@]}"}; do [[ $path != "$place" ]] || continue 2; done
        fail model-once "$(rel "$path"): an .onnx file outside the models' places"
    done < <(each_named -iname '*.onnx')
}
# model_copy <path> <the model's place> <model>
# shellcheck disable=SC2317 # called by name through each_with_hash
model_copy() { [[ $1 == "$2" ]] || fail model-once "$(rel "$1") has the $3 model's SHA-256"; }

# The extension's own version, read once: empty without --extension-version
# or when the file is refused (rule_version reports that).
extension_version=""
if [[ -n $extension_file ]]; then
    extension_version=$("$scripts/extension-version.sh" "$extension_file" 2>/dev/null) || extension_version=""
fi

rule_plist() {
    local minimum version plist xml release_form=0
    if ! plist_parses "$host_plist"; then
        fail plist "Contents/Info.plist is missing or cannot be read"
    fi
    [[ $(plist_value "$host_plist" CFBundleIdentifier) == "$APP_ID" ]] ||
        fail plist "CFBundleIdentifier is not $APP_ID"
    [[ $(plist_value "$host_plist" CFBundleExecutable) == "$EXECUTABLE" ]] ||
        fail plist "CFBundleExecutable is not $EXECUTABLE"
    minimum=$(plist_value "$host_plist" LSMinimumSystemVersion)
    [[ $minimum =~ $VERSION ]] || fail plist "LSMinimumSystemVersion '$minimum' is not a version"
    version=$(plist_value "$host_plist" CFBundleVersion)
    [[ $version =~ $BUILD_NUMBER ]] || fail plist "CFBundleVersion '$version' is not one to three integers separated by periods"
    [[ -n $(plist_value "$host_plist" NSHumanReadableCopyright) ]] || fail plist "NSHumanReadableCopyright is missing or empty"
    [[ $(plist_value "$host_plist" LSApplicationCategoryType) == public.app-category.video ]] ||
        fail plist "LSApplicationCategoryType is not public.app-category.video"
    # Garim is the one value HostApp/Info.plist.in writes; macOS would also
    # resolve Garim.icns, but the check pins the template's form.
    [[ $(plist_value "$host_plist" CFBundleIconFile) == Garim ]] || fail plist "CFBundleIconFile is not Garim"
    # A release bundle (Config/Version.cmake with GARIM_RELEASE ON) is told
    # by its host: CFBundleVersion is the version string itself.
    [[ -z $version || $version != "$(plist_value "$host_plist" CFBundleShortVersionString)" ]] || release_form=1
    if ((release_form)) && [[ -z $extension_file && ${#EXTENSIONS[@]} -gt 0 ]]; then
        note "plist: the extension's CFBundleVersion is not compared in a release bundle (no --extension-version)"
    fi
    for plist in "$host_plist" ${EXTENSIONS[@]+"${EXTENSIONS[@]/%//Contents/Info.plist}"}; do
        if ! plist_parses "$plist"; then
            fail plist "$(rel "$plist") is missing or cannot be read"
            continue
        fi
        # An unexpanded Xcode build setting.
        xml=$(plutil -convert xml1 -o - "$plist" 2>/dev/null || true)
        # shellcheck disable=SC2016 # the literal characters $(, never expanded
        if grep -qF '$(' <<<"$xml"; then
            fail plist "$(rel "$plist") holds an unexpanded \$(...)"
        fi
        [[ $plist != "$host_plist" ]] || continue
        # A build number in every form, also where nothing compares it.
        [[ $(plist_value "$plist" CFBundleVersion) =~ $BUILD_NUMBER ]] ||
            fail plist "$(rel "$plist")'s CFBundleVersion '$(plist_value "$plist" CFBundleVersion)' is not one to three integers separated by periods"
        if ((!release_form)); then
            [[ $(plist_value "$plist" CFBundleVersion) == "$version" ]] ||
                fail plist "$(rel "$plist")'s CFBundleVersion differs from the host's ($version)"
        elif [[ -n $extension_version ]]; then
            [[ $(plist_value "$plist" CFBundleVersion) == "$extension_version" ]] ||
                fail plist "$(rel "$plist")'s CFBundleVersion is not the extension's version $extension_version"
        fi
    done
}

rule_version() {
    rule_version_of_the_host
    rule_version_of_the_extensions
}
rule_version_of_the_host() {
    local want
    if [[ -z $workspace_manifest ]]; then note "version: not compared with the workspace (no --workspace-manifest)"; return; fi
    if ! want=$("$scripts/workspace-version.sh" "$workspace_manifest" 2>&1); then fail version "$want"; return; fi
    [[ $(plist_value "$host_plist" CFBundleShortVersionString) == "$want" ]] ||
        fail version "$(rel "$host_plist")'s CFBundleShortVersionString '$(plist_value "$host_plist" CFBundleShortVersionString)' is not the workspace version $want"
    ((release == 0)) || [[ $(plist_value "$host_plist" CFBundleVersion) == "$want" ]] ||
        fail version "$(rel "$host_plist")'s CFBundleVersion is not the workspace version $want (a release bundle)"
}
rule_version_of_the_extensions() {
    local want plist
    if [[ -z $extension_file ]]; then
        note "version: the extension's CFBundleShortVersionString is not compared (no --extension-version)"
        return
    fi
    if ! want=$("$scripts/extension-version.sh" "$extension_file" 2>&1); then fail version "$want"; return; fi
    for plist in ${EXTENSIONS[@]+"${EXTENSIONS[@]/%//Contents/Info.plist}"}; do
        [[ $(plist_value "$plist" CFBundleShortVersionString) == "$want" ]] ||
            fail version "$(rel "$plist")'s CFBundleShortVersionString '$(plist_value "$plist" CFBundleShortVersionString)' is not the extension's version $want"
        ((release == 0)) || [[ $(plist_value "$plist" CFBundleVersion) == "$want" ]] ||
            fail version "$(rel "$plist")'s CFBundleVersion is not the extension's version $want (a release bundle)"
    done
}

# The camera usage description macOS shows when Garim asks for the camera:
# the plist's value, and one InfoPlist.strings per language bundle-host.sh
# writes from i18n/<language>/macos.ftl. With --i18n the set of .lproj
# folders is exactly the languages languages.sh lists (a refusal of that
# reader is a violation with its own message, and the set is not compared).
# That these texts equal the fluent files' is a test of the assembly
# (check-bundle-contents-test.sh), not of this check; the extension's text is
# compared with its fluent file when --i18n names the repository's i18n
# directory (usage_of_extension).
rule_usage() {
    local keys english entries=() entry file files listed
    keys=$(plutil -convert xml1 -o - "$host_plist" 2>/dev/null | grep -o '<key>[^<]*UsageDescription</key>' || true)
    [[ $keys == '<key>NSCameraUsageDescription</key>' ]] ||
        fail usage "the host's plist's *UsageDescription keys are not exactly NSCameraUsageDescription"
    english=$(plist_value "$host_plist" NSCameraUsageDescription)
    [[ -n $english ]] || fail usage "the host's plist has no NSCameraUsageDescription text"
    while IFS= read -r -d '' entry; do entries+=("$(basename "$entry")"); done < <(find "$contents/Resources" \
        -mindepth 1 -maxdepth 1 -iname '*.lproj' -print0 2>/dev/null)
    if [[ -z $i18n ]]; then
        note "usage: the localisations are not compared with the i18n directories (no --i18n)"
    elif listed=$("$scripts/languages.sh" "$i18n" 2>&1); then
        usage_languages "$listed" ${entries[@]+"${entries[@]}"}
    else
        fail usage "$listed"
    fi
    is_one_of en.lproj ${entries[@]+"${entries[@]}"} || fail usage "Contents/Resources must hold en.lproj"
    # Nothing else macOS could read the plist's localised text from.
    while IFS= read -r -d '' entry; do
        fail usage "$(rel "$entry"): Contents/Resources holds no InfoPlist.* beside the .lproj directories"
    done < <(find "$contents/Resources" -mindepth 1 -maxdepth 1 -iname 'InfoPlist.*' -print0 2>/dev/null)
    # Every folder found is held to the one form, an extra one too.
    for entry in ${entries[@]+"${entries[@]}"}; do
        files=()
        while IFS= read -r -d '' file; do files+=("$(basename "$file")"); done < <(find \
            "$contents/Resources/$entry" -mindepth 1 -maxdepth 1 -print0 2>/dev/null)
        if [[ ${#files[@]} -ne 1 || ${files[0]} != InfoPlist.strings ]]; then
            fail usage "$(rel "$contents/Resources/$entry") must hold only InfoPlist.strings; it holds ${#files[@]} entries"
        fi
        usage_strings "$entry" "$english"
    done
    usage_of_extension
}

# is_one_of <name> [name...]: whether the first name is among the others,
# compared byte for byte.
is_one_of() {
    local name=$1 other
    shift
    for other; do [[ $other != "$name" ]] || return 0; done
    return 1
}

# usage_languages <the listed tags, one per line> [the .lproj names found...]:
# each listed tag has its <tag>.lproj, and each name found is a listed tag's.
# Names are compared whole, so a newline in a folder's name separates
# nothing.
usage_languages() {
    local listed=$1 tag entry tags=()
    shift
    while IFS= read -r tag; do tags+=("$tag"); done <<<"$listed"
    for tag in "${tags[@]}"; do
        is_one_of "$tag.lproj" "$@" || fail usage "Contents/Resources lacks $tag.lproj, which i18n/$tag calls for"
    done
    for entry; do
        if [[ $entry != *.lproj ]] || ! is_one_of "${entry%.lproj}" "${tags[@]}"; then
            fail usage "$(rel "$contents/Resources/$entry") is a folder no directory of i18n names"
        fi
    done
}

# The extension's usage text, what System Settings shows where it lists
# camera extensions: never empty and, with --i18n, the text bundle-host.sh
# sets from <dir>/en/macos-extension.ftl. A refusal of the reader is a
# violation with the reader's own message, and the other rules still run.
usage_of_extension() {
    local path text want="" compare=0
    if [[ -z $i18n ]]; then
        note "usage: the extension's text is not compared with the fluent file (no --i18n)"
    elif want=$("$scripts/usage-string.sh" --message extension-usage-description "$i18n/en/macos-extension.ftl" 2>&1); then
        compare=1
    else
        fail usage "$want"
    fi
    for path in ${EXTENSIONS[@]+"${EXTENSIONS[@]}"}; do
        text=$(plist_value "$path/Contents/Info.plist" NSSystemExtensionUsageDescription)
        if [[ -z $text ]]; then
            fail usage "$(rel "$path")'s NSSystemExtensionUsageDescription is missing or empty"
        elif ((compare)) && [[ $text != "$want" ]]; then
            fail usage "$(rel "$path")'s NSSystemExtensionUsageDescription is not the text of i18n/en/macos-extension.ftl"
        fi
    done
}

# usage_strings <the .lproj folder's name> <the plist's value>
usage_strings() {
    local strings=$contents/Resources/$1/InfoPlist.strings lines matching value
    if [[ ! -f $strings || -L $strings ]]; then
        fail usage "$(rel "$strings") is missing or not a regular file"
        return
    fi
    if ! plist_parses "$strings"; then
        fail usage "$(rel "$strings") does not pass plutil -lint"
        return
    fi
    # The check accepts only the form bundle-host.sh writes: one line,
    # "NSCameraUsageDescription" = "<text, \ and " escaped>"; in UTF-8. A
    # second key, a repeated key (plutil keeps only the last), a comment, a
    # value over two lines, a UTF-16 or a binary file fails here.
    lines=$(wc -l <"$strings" | tr -d ' ')
    matching=$(LC_ALL=C grep -cE '^"NSCameraUsageDescription" = "([^"\\]|\\.)*";$' "$strings" || true)
    if [[ $lines != 1 || $matching != 1 ]]; then
        fail usage "$(rel "$strings") is not the one line bundle-host.sh writes"
    fi
    value=$(plist_value "$strings" NSCameraUsageDescription)
    [[ -n $value ]] || fail usage "$(rel "$strings") has no NSCameraUsageDescription text"
    if [[ $1 == en.lproj && $value != "$2" ]]; then
        fail usage "the host's plist's NSCameraUsageDescription differs from $(rel "$strings")"
    fi
}

# Every file lipo reads must be a thin arm64 Mach-O file. lipo calls a
# universal file with one arm64 slice "arm64" all the same, so only the
# file's first four bytes tell: MH_MAGIC_64 as a little-endian file, arm64
# among them, stores it (<mach-o/loader.h>); a universal file begins with
# FAT_MAGIC or FAT_MAGIC_64 (<mach-o/fat.h>). One exact value passes here;
# the architecture is the lipo test's to judge.
rule_arch() {
    local i magic thin=cffaedfe
    for ((i = 0; i < ${#MACHOS[@]}; i++)); do
        [[ ${ARCHS[i]} == arm64 ]] || fail arch "$(rel "${MACHOS[i]}") holds ${ARCHS[i]}, not arm64 only"
        magic=$(od -An -tx1 -N4 "${MACHOS[i]}" 2>/dev/null || true)
        magic=${magic//[[:space:]]/}
        [[ $magic == "$thin" ]] || fail arch "$(rel "${MACHOS[i]}") does not begin with the thin 64-bit Mach-O magic (a universal file, or another form)"
    done
}

# slice_minimums <file> <arch>: the minimum macOS of one slice, from
# LC_BUILD_VERSION's minos or LC_VERSION_MIN_MACOSX's version (never another
# command's "version" field, such as LC_SOURCE_VERSION's).
slice_minimums() {
    otool -arch "$2" -l "$1" 2>/dev/null | awk '
        $1 == "cmd" { cmd = $2 }
        cmd == "LC_BUILD_VERSION" && $1 == "minos" { print $2 }
        cmd == "LC_VERSION_MIN_MACOSX" && $1 == "version" { print $2 }' || true
}

# version_above <a> <b>: whether version a is above b, field by field, in
# base 10 (a leading zero is not octal).
version_above() {
    local i
    local -a a b
    IFS=. read -r -a a <<<"$1"
    IFS=. read -r -a b <<<"$2"
    for i in 0 1 2; do
        if ((10#${a[i]:-0} > 10#${b[i]:-0})); then return 0; fi
        if ((10#${a[i]:-0} < 10#${b[i]:-0})); then return 1; fi
    done
    return 1
}

rule_minimum() {
    local plist_minimum i path arch found minimum
    plist_minimum=$(plist_value "$host_plist" LSMinimumSystemVersion)
    [[ $plist_minimum =~ $VERSION ]] || plist_minimum=""
    for ((i = 0; i < ${#MACHOS[@]}; i++)); do
        path=${MACHOS[i]}
        for arch in ${ARCHS[i]}; do
            found=$(slice_minimums "$path" "$arch")
            [[ -n $found ]] || found=none
            for minimum in $found; do
                if [[ ! $minimum =~ ^[0-9]+(\.[0-9]+)*$ ]]; then
                    fail minimum-unreadable "$(rel "$path") ($arch) has no readable minimum macOS version"
                elif [[ -n $plist_minimum ]]; then
                    minimum_of_slice "$path" "$arch" "$minimum" "$plist_minimum"
                fi
            done
        done
    done
}

minimum_of_slice() {
    local where
    where="$(rel "$1") ($2)"
    if version_above "$3" "$4"; then
        if [[ $minimum_mode == report ]]; then
            echo "check-bundle: minimum (reported): $where needs macOS $3, the plist says $4"
        else
            fail minimum "$where needs macOS $3, the plist says $4"
        fi
    fi
    if [[ $3 != "$4" && ($1 == "$host_executable" || $1 == *.systemextension/Contents/MacOS/*) ]]; then
        note "minimum: $where is built for macOS $3, the plist says $4"
    fi
}

# A dependency (every LC_*DYLIB command but LC_ID_DYLIB: load, weak,
# re-export, upward, lazy) is either a system library, a path under
# /usr/lib/ or /System/Library/ with no ".." part, or @rpath/<name> where
# <name> is one plain file name and Contents/Frameworks/<name> is a regular
# file (HELD collects those names); a file under the extension has no
# @rpath dependency, since it would be looked for in the extension's own
# Frameworks, which the bundle does not have. A run path (LC_RPATH) is tied
# to a place: @loader_path (the file's own directory, which for a library
# is Contents/Frameworks) in any file; /usr/lib or a path under /usr/lib/
# with no ".." part in any file; @executable_path/../Frameworks only in the
# host executable Contents/MacOS/Garim. Nothing else.
# The runtime's own install name (LC_ID_DYLIB) is not a dependency; the
# host loads the runtime by absolute path (ADR-0007) and has no load command
# for it.
#
# What the real parts carry: the ONNX Runtime library one run path,
# @loader_path; the extension /usr/lib/swift; the C and Rust executables
# none.
HELD=()
rule_dependencies() {
    local i arch kind name
    for ((i = 0; i < ${#MACHOS[@]}; i++)); do
        for arch in ${ARCHS[i]}; do
            while IFS=' ' read -r kind name; do
                dependency_holds "$kind" "$name" "${MACHOS[i]}" ||
                    fail dependencies "$(rel "${MACHOS[i]}") ($arch): $kind $name"
            done < <(load_commands "${MACHOS[i]}" "$arch")
        done
    done
}

without_climbing() { [[ "$1/" != */../* ]]; }

# dependency_holds <kind> <name> <file that carries it>
dependency_holds() {
    case $1 in
    dylib)
        if [[ $2 == /usr/lib/* || $2 == /System/Library/* ]]; then
            without_climbing "$2"
        elif [[ $2 == @rpath/* && $3 != "$contents/Library/SystemExtensions/"* ]]; then
            local held=${2#@rpath/}
            [[ $held =~ ^[A-Za-z0-9._+-]+$ && $held != . && $held != .. ]] || return 1
            [[ -f $contents/Frameworks/$held && ! -L $contents/Frameworks/$held ]] || return 1
            HELD+=("$held")
        else
            return 1
        fi
        ;;
    rpath)
        [[ $2 != @loader_path ]] || return 0
        [[ $2 != @executable_path/../Frameworks || $3 != "$contents/MacOS/$EXECUTABLE" ]] || return 0
        [[ $2 == /usr/lib || $2 == /usr/lib/* ]] && without_climbing "$2"
        ;;
    *) return 1 ;;
    esac
}

# load_commands <file> <arch>: "dylib <name>" for every LC_*DYLIB command but
# LC_ID_DYLIB, "rpath <path>" for every LC_RPATH; "unreadable -" when otool
# fails.
load_commands() {
    otool -arch "$2" -l "$1" 2>/dev/null | awk '
        function value(l) { sub(/^ *[a-z]+ /, "", l); sub(/ \(offset [0-9]+\)$/, "", l); return l }
        $1 == "cmd" { cmd = $2 }
        $1 == "name" && cmd ~ /^LC_.*DYLIB$/ && cmd != "LC_ID_DYLIB" { print "dylib " value($0) }
        $1 == "path" && cmd == "LC_RPATH" { print "rpath " value($0) }' || echo "unreadable -"
}

# ADR-0019's "nowhere else" for libraries: Contents/Frameworks holds the
# runtime library and the files an accepted @rpath dependency names, and no
# library lies outside it: a Mach-O dylib or loadable bundle (MH_BUNDLE), or
# a name ending in .dylib or .so in any case. Runs after rule_dependencies
# (HELD).
rule_libraries_in_frameworks() {
    local path i
    while IFS= read -r -d '' path; do
        [[ $path == "$runtime" ]] || is_held "$path" ||
            fail layout "$(rel "$path"): Contents/Frameworks holds only the runtime library and the libraries an @rpath dependency names"
    done < <(find "$contents/Frameworks" -mindepth 1 -print0 2>/dev/null)
    for ((i = 0; i < ${#FILES[@]}; i++)); do
        path=${FILES[i]}
        [[ ${path%/*} != "$contents/Frameworks" ]] || continue
        if has_library_name "$path" || { is_macho "$path" && is_dylib "$path"; }; then
            fail layout "$(rel "$path"): a dynamic library outside Contents/Frameworks"
        fi
    done
}
is_held() {
    local held
    [[ $(dirname "$1") == "$contents/Frameworks" ]] || return 1
    for held in ${HELD[@]+"${HELD[@]}"}; do [[ $(basename "$1") != "$held" ]] || return 0; done
    return 1
}
is_dylib() { otool -arch all -hv "$1" 2>/dev/null | awk '$5 == "DYLIB" || $5 == "BUNDLE" { found = 1 } END { exit !found }'; }
has_library_name() {
    case ${1##*.} in [Dd][Yy][Ll][Ii][Bb] | [Ss][Oo]) return 0 ;; *) return 1 ;; esac
}

# The Swift tool's bundle has the same name and identifier as the host's.
# It already fails `layout` (it carries no runtime library); this rule
# refuses it a second time, explicitly.
rule_not_the_tool() {
    local libraries
    is_macho "$host_executable" || return 0
    libraries=$(otool -L "$host_executable" 2>/dev/null || true)
    if grep -q libswiftCore <<<"$libraries"; then
        fail not-the-tool "$(rel "$host_executable") loads libswiftCore: this is the Swift tool's bundle, not the host's"
    fi
}

# licence_file <path under Contents/Resources/licenses>: present as a file, and not empty.
licence_file() {
    if [[ ! -f $contents/Resources/licenses/$1 ]]; then
        fail licences "Contents/Resources/licenses/$1 is missing"
    elif [[ ! -s $contents/Resources/licenses/$1 ]]; then
        fail licences "Contents/Resources/licenses/$1 is empty"
    fi
}

rule_licences() {
    local f model tree
    for f in "${LICENCES[@]}"; do licence_file "$f"; done
    # A model whose directory beside the manifest holds a NOTICE ships it
    # (Apache-2.0 section 4(d)); the manifest is models/MANIFEST.toml.
    tree=$(dirname -- "$manifest")
    for model in "${MODELS[@]}"; do
        [[ ! -f $tree/$model/NOTICE ]] || licence_file "models/$model/NOTICE"
    done
    rule_page
    rule_source
}

# The page is about.hbs rendered whole: it holds PAGE_MARK and the closing
# </html>, and not the template's {{#each directive (a licence text may hold
# braces of its own, so only the directive marks a page left unrendered).
rule_page() {
    local page=$contents/Resources/licenses/$PAGE
    if [[ -f $page ]]; then
        if [[ ! -s $page ]]; then
            fail licences "Contents/Resources/licenses/$PAGE is empty"
            return
        fi
        grep -qF -- "$PAGE_MARK" "$page" || fail licences "Contents/Resources/licenses/$PAGE is not made from about.hbs"
        ! grep -qF -- '{{#each' "$page" || fail licences "Contents/Resources/licenses/$PAGE holds {{ (a template not rendered)"
        grep -qF -- '</html>' "$page" || fail licences "Contents/Resources/licenses/$PAGE has no </html> (cut short)"
    elif ((release)); then
        fail licences "Contents/Resources/licenses/$PAGE is missing (a release bundle carries it)"
    else
        note "licence files: no $PAGE (not a release check)"
    fi
}

# SOURCE.txt is exactly one line and its newline, "<REPOSITORY_URL>
# <reference>": the tag v<CFBundleShortVersionString>, or, outside a release
# check, a full 40-digit commit id (what a build without a tag names). A tag
# of another version fails, so a stale file does not pass.
rule_source() {
    local source=$contents/Resources/licenses/SOURCE.txt content line reference tag
    if [[ ! -f $source ]]; then
        if ((release)); then
            fail licences "Contents/Resources/licenses/SOURCE.txt is missing (a release bundle carries it)"
        else
            note "licence files: no SOURCE.txt (not a release check)"
        fi
        return
    fi
    # The whole content: the x keeps the trailing newlines that $(...) drops.
    content=$(cat "$source" 2>/dev/null && printf x) || content=x
    content=${content%x}
    line=${content%$'\n'}
    reference=${line#"$REPOSITORY_URL "}
    tag=v$(plist_value "$host_plist" CFBundleShortVersionString)
    # $(...) drops NUL bytes, so the accepted line is compared with the file
    # byte for byte.
    if [[ $content != "$line"$'\n' || $line == *$'\n'* || $line != "$REPOSITORY_URL $reference" ]] ||
        ! source_reference_holds "$reference" "$tag" ||
        ! printf '%s\n' "$line" | cmp -s - "$source"; then
        if ((release)); then
            fail licences "Contents/Resources/licenses/SOURCE.txt is not one line '$REPOSITORY_URL $tag' (a release bundle names its tag)"
        else
            fail licences "Contents/Resources/licenses/SOURCE.txt is not one line '$REPOSITORY_URL $tag' or '$REPOSITORY_URL <full commit id>'"
        fi
    fi
}
# source_reference_holds <reference> <tag>
source_reference_holds() {
    [[ $2 != v ]] && [[ $1 == "$2" ]] && return 0
    ((release == 0)) && [[ $1 =~ ^[0-9a-f]{40}$ ]]
}

# The entry's XML form is compared line by line, so that a value plutil
# prints over two lines (one with a newline in it), or another type, fails.
# The same test as lib-update-entry.sh's read_developer_team, written here
# so that the checker does not source the library whose output it checks.
rule_developer_team() {
    local LC_ALL=C xml line form='^<string>[A-Z0-9]{10}</string>$'
    local -a lines=()
    if ! xml=$(plutil -extract GarimDeveloperTeam xml1 -o - "$host_plist" 2>/dev/null); then
        ((developer_team_required == 0)) || fail developer-team "Contents/Info.plist has no GarimDeveloperTeam"
        return 0
    fi
    # $( ) drops the final newline; the here-string gives it back.
    while IFS= read -r line; do lines+=("$line"); done <<<"$xml"
    if [[ ${#lines[@]} -ne 5 ||
        ${lines[0]} != '<?xml version="1.0" encoding="UTF-8"?>' ||
        ${lines[1]} != '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">' ||
        ${lines[2]} != '<plist version="1.0">' ||
        ${lines[4]} != '</plist>' ||
        ! ${lines[3]} =~ $form ]]; then
        fail developer-team "Contents/Info.plist's GarimDeveloperTeam is not one string of ten characters A-Z and 0-9"
    fi
}

# Names only: xattr without -l or -p prints "<path>: <name>" and never a value.
# Other attributes (com.apple.provenance, a signature's) are left alone.
rule_attributes() {
    local listing line path name
    if ! listing=$(xattr -rs "$app" 2>/dev/null); then
        fail attributes "the bundle's extended attributes could not be read"
        return 0
    fi
    while IFS= read -r line; do
        for name in com.apple.quarantine com.apple.metadata:kMDItemWhereFroms; do
            [[ $line == *": $name" ]] || continue
            path=${line%": $name"}
            if [[ $path == "$app" ]]; then path=.; else path=$(rel "$path"); fi
            fail attributes "$path carries $name"
        done
    done <<<"$listing"
}

# The "Garim is not running" picture of each extension. The header is read
# byte by byte (od), so no image tool is needed and nothing is decoded: the
# signature, IHDR, the size (big-endian), the bit depth and the colour type.
# A palette, grey-scale or 16-bit file is refused: the extension draws the
# picture into an 8-bit RGB buffer, and only for 8-bit RGB is every value
# known to arrive unchanged.
PNG_HEADER='137 80 78 71 13 10 26 10 [0-9]+ [0-9]+ [0-9]+ [0-9]+ 73 72 68 82 0 0 5 0 0 0 2 208 8 (2|6)'
rule_not_running() {
    local path picture header f carried=0
    for path in ${EXTENSIONS[@]+"${EXTENSIONS[@]}"}; do
        picture=$path/Contents/Resources/not-running.png
        if [[ ! -e $picture && ! -L $picture ]]; then
            fail not-running "$(rel "$picture") is missing"
            continue
        fi
        if [[ -L $picture || ! -f $picture ]]; then
            fail not-running "$(rel "$picture") is not a regular file"
            continue
        fi
        carried=1
        header=$(od -An -tu1 -N26 "$picture" 2>/dev/null | tr -s ' \n' '  ' || true)
        header=${header# }
        header=${header% }
        [[ $header =~ ^$PNG_HEADER$ ]] ||
            fail not-running "$(rel "$picture") is not a PNG of 1280x720, 8-bit RGB or RGBA (colour type 2 or 6)"
        [[ -z $not_running ]] || cmp -s "$not_running" "$picture" ||
            fail not-running "$(rel "$picture") is not the file --not-running names"
    done
    ((carried)) || return 0
    for f in assets/icons/LICENSE THIRD_PARTY.md; do
        [[ -f $contents/Resources/licenses/$f && -s $contents/Resources/licenses/$f ]] ||
            fail not-running "the extension carries the not-running picture, so Contents/Resources/licenses/$f must be there and not empty"
    done
}

rule_layout
rule_agent
rule_runtime_once
rule_model_once
rule_plist
rule_version
rule_usage
rule_arch
rule_minimum
rule_dependencies
rule_libraries_in_frameworks
rule_not_the_tool
rule_licences
rule_developer_team
rule_attributes
rule_not_running
exit "$failed"
