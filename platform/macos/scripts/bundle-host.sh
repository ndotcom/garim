#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Assembles the host bundle Garim.app in ADR-0019's layout from files that
# already exist: the cargo-built host, the ONNX Runtime library and its two
# licence files, the built camera extension, the configured plist and the
# launch agent's property list; the
# bundled models (YuNet, the face landmarks and the two person segmentation
# models) with their model cards and each one's NOTICE where the model's
# directory holds one, the licences, the app icon (assets/icon/,
# see its SOURCES.md), the camera usage description
# (i18n/<language>/macos.ftl) and the extension's usage description
# (i18n/en/macos-extension.ftl), both read by usage-string.sh, and the
# camera extension's "Garim is not running" picture
# (assets/not-running/, see its SOURCES.md) come from this repository.
# Builds nothing, signs nothing, runs nothing of what it copies.
# Check the result with check-bundle.sh. Called by CMake's GarimHostBundle
# target.
#
# usage: bundle-host.sh --host <file> --runtime-dir <dir> --extension <dir.systemextension>
#                       --plist <file> --agent <plist> [--third-party-licences <file>]
#                       [--source <line>] --out <.../HostBundle>
#
# --agent: the launch agent's property list
# (HostApp/me.netwalk.garim.camera-start.plist), copied unchanged to
# Contents/Library/LaunchAgents/ (ADR-0012 item 2).
#
# --third-party-licences: the licence page THIRD_PARTY_LICENSES.html made
# from about.hbs, copied to Contents/Resources/licenses/. --source: the one
# line written to Contents/Resources/licenses/SOURCE.txt, "<repository URL>
# <tag or full commit id>", which says where Garim's own source for this
# build is.
# Both are optional for a development bundle; check-bundle.sh --release
# requires them.
#
# Output: <out>/Garim.app, replaced if it exists. Exit 64 for bad usage.

set -euo pipefail

repository=$(cd "$(dirname "$0")/../../.." && pwd)
# The models the bundle carries, by their directory under models/, which is
# also each one's manifest name (check-bundle.sh holds its own list and
# checks each place by the manifest).
bundled_models=(yunet face_landmarks_detector selfie_segmenter_landscape selfie_multiclass)

usage() {
    [[ -z ${1:-} ]] || echo "bundle-host: $1" >&2
    echo "usage: $0 --host <file> --runtime-dir <dir> --extension <dir.systemextension> --plist <file> --agent <plist> [--third-party-licences <file>] [--source <line>] --out <.../HostBundle>" >&2
    exit 64
}

host="" runtime_dir="" extension="" plist="" agent="" out="" page="" source=""
while [[ $# -gt 0 ]]; do
    # A value that is missing, empty or another option is refused: CMake
    # passes an unset cache variable as an empty argument.
    [[ $# -ge 2 && -n $2 && $2 != --* ]] || usage "$1 needs a value"
    case $1 in
    --host) host=$2 ;;
    --runtime-dir) runtime_dir=${2%/} ;;
    --extension) extension=${2%/} ;;
    --plist) plist=$2 ;;
    --agent) agent=$2 ;;
    --third-party-licences) page=$2 ;;
    --source) source=$2 ;;
    --out) out=${2%/} ;;
    *) usage "unknown argument $1" ;;
    esac
    shift 2
done
for name in host runtime_dir extension plist agent out; do
    [[ -n ${!name} ]] || usage "--${name/_/-} is required"
done
[[ -f $host ]] || usage "--host $host is not a file"
[[ -f $plist ]] || usage "--plist $plist is not a file"
[[ -f $agent ]] || usage "--agent $agent is not a file"
[[ -z $page || (-f $page && -s $page) ]] || usage "--third-party-licences $page is not a file that holds something"
[[ $source != *$'\n'* && $source != *$'\r'* ]] || usage "--source must be one line"
for f in libonnxruntime.dylib LICENSE ThirdPartyNotices.txt; do
    [[ -f $runtime_dir/$f ]] || usage "--runtime-dir $runtime_dir has no $f"
done
# A wrong path for the extension (a CMake generator expression gone wrong)
# fails here, loudly.
[[ -d $extension && $extension == *.systemextension ]] ||
    usage "--extension $extension is not a .systemextension directory"
# The output is removed and rewritten, so its place is fixed by name.
[[ $(basename "$out") == HostBundle ]] || usage "--out $out must end in /HostBundle"

# model_files[i] is the one .onnx file of bundled_models[i]. An unmatched
# glob stays the pattern itself, which is not a file.
model_files=()
for name in "${bundled_models[@]}"; do
    models=("$repository/models/$name"/*.onnx)
    [[ ${#models[@]} -eq 1 && -f ${models[0]} ]] ||
        { echo "bundle-host: models/$name must hold exactly one .onnx file" >&2; exit 1; }
    model_files+=("${models[0]}")
done
icon=$repository/assets/icon/Garim.icns
[[ -f $icon && -s $icon ]] || { echo "bundle-host: $icon is missing or empty" >&2; exit 1; }
# The extension's usage text (what System Settings shows where it lists
# camera extensions), English only, read before anything is written: a
# missing or refused fluent file fails here, with the reader's message,
# and a previous bundle at --out stays as it was.
extension_text=$("$(dirname "$0")/usage-string.sh" --message extension-usage-description \
    "$repository/i18n/en/macos-extension.ftl")
# The languages the bundle carries: one per directory of i18n/, as
# languages.sh lists them, each with its macos.ftl. Each text is read once
# here, before anything is written, so that a refused one leaves a previous
# bundle as it was. This read discards what it prints (it goes to
# /dev/null) and does not run plutil -lint; the writing read below does, so
# a text only that check refuses (a code point above U+10FFFF) still fails
# after the old bundle is gone.
language_list=$("$(dirname "$0")/languages.sh" "$repository/i18n")
languages=() usage_files=()
while IFS= read -r language; do
    languages+=("$language")
    usage_files+=("$repository/i18n/$language/macos.ftl")
done <<<"$language_list"
for f in "${usage_files[@]}"; do
    "$(dirname "$0")/usage-string.sh" "$f" >/dev/null
done

# Each input with its SHA-256, so a stale path (an old CMake cache value)
# shows in the build log.
for f in "$host" "$plist" "$agent" "$runtime_dir/libonnxruntime.dylib" "$extension"/Contents/MacOS/* \
    "${model_files[@]}" "$icon" "${usage_files[@]}" "$repository/i18n/en/macos-extension.ftl" \
    ${page:+"$page"}; do
    echo "bundle-host: $(shasum -a 256 "$f")"
done
[[ -z $source ]] || echo "bundle-host: source: $source"

# The old bundle is removed below, so that removal must never leave the
# named place: a linked HostBundle or Garim.app is refused, and the
# directory is resolved (pwd -P, also absolute for the asset licences,
# which are copied from the repository's root) and its name checked again.
# A link in a PARENT of --out is followed; the place removed is still a
# directory named HostBundle/Garim.app, checked after resolving.
[[ ! -L $out ]] || usage "--out $out is a symbolic link"
mkdir -p "$out"
out=$(cd "$out" && pwd -P)
[[ $(basename "$out") == HostBundle ]] || usage "--out resolves to $out, which does not end in /HostBundle"
app=$out/Garim.app
[[ ! -L $app ]] || usage "$app is a symbolic link"
if [[ -e $app ]]; then
    rm -r "$app"
fi
contents=$app/Contents
licenses=$contents/Resources/licenses
mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Library/SystemExtensions" \
    "$licenses/onnxruntime"

cp "$plist" "$contents/Info.plist"
cp "$host" "$contents/MacOS/Garim"
cp "$runtime_dir/libonnxruntime.dylib" "$contents/Frameworks/libonnxruntime.dylib"
for ((i = 0; i < ${#bundled_models[@]}; i++)); do
    bundled=${bundled_models[i]}
    mkdir -p "$contents/Resources/models/$bundled" "$licenses/models/$bundled"
    cp "${model_files[i]}" "$contents/Resources/models/$bundled/"
    cp "$repository/models/$bundled/LICENSE" "$repository/models/$bundled/MODEL_CARD.md" "$licenses/models/$bundled/"
    # Apache-2.0 section 4(d): a model that brings a NOTICE ships with it.
    [[ ! -f $repository/models/$bundled/NOTICE ]] || cp "$repository/models/$bundled/NOTICE" "$licenses/models/$bundled/"
done
cp "$icon" "$contents/Resources/Garim.icns"
cp "$repository/LICENSE" "$repository/THIRD_PARTY.md" "$licenses/"
[[ -z $page ]] || cp "$page" "$licenses/THIRD_PARTY_LICENSES.html"
[[ -z $source ]] || printf '%s\n' "$source" >"$licenses/SOURCE.txt"
cp "$runtime_dir/LICENSE" "$runtime_dir/ThirdPartyNotices.txt" "$licenses/onnxruntime/"
# That script reads assets/ relative to the working directory.
(cd "$repository" && bash scripts/package_asset_licences.sh "$licenses")
ditto "$extension" "$contents/Library/SystemExtensions/$(basename "$extension")"

# extension-inputs: begin
# The extension's usage text, set in this bundle's own copy: the build's
# extension, which the development tool's bundle embeds too, keeps its
# development sentence.
embedded=$contents/Library/SystemExtensions/$(basename "$extension")
plutil -replace NSSystemExtensionUsageDescription -string "$extension_text" "$embedded/Contents/Info.plist"
# The "Garim is not running" picture the extension sends when no host feeds
# it (ADR-0012 rule 1); extension-inputs.sh hashes the file.
mkdir -p "$embedded/Contents/Resources"
cp "$repository/assets/not-running/not-running.png" "$embedded/Contents/Resources/not-running.png"
# extension-inputs: end

# The host's launch agent (ADR-0012 item 2), outside the marked block: it is
# the host's file, not the extension's.
mkdir -p "$contents/Library/LaunchAgents"
cp "$agent" "$contents/Library/LaunchAgents/me.netwalk.garim.camera-start.plist"

# The camera usage description, from the fluent files: one InfoPlist.strings
# per language (one per directory of i18n/, as languages.sh lists them), and
# the English text in the plist. usage-string.sh refuses a text it cannot
# carry safely, and that fails the assembly. plutil sets the plist's value,
# so the text is never pasted into XML.
for language in "${languages[@]}"; do
    mkdir -p "$contents/Resources/$language.lproj"
    "$(dirname "$0")/usage-string.sh" "$repository/i18n/$language/macos.ftl" \
        "$contents/Resources/$language.lproj/InfoPlist.strings"
done
english=$(plutil -extract NSCameraUsageDescription raw -o - "$contents/Resources/en.lproj/InfoPlist.strings")
plutil -replace NSCameraUsageDescription -string "$english" "$contents/Info.plist"

echo "bundle-host: assembled $app (unsigned)"
