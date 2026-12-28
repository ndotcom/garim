#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Lists the languages the host bundle carries, for bundle-host.sh (one
# <tag>.lproj per line) and check-bundle.sh --i18n (which requires exactly
# that set): one per directory of the repository's i18n/, the tag being the
# directory's name unchanged. Apple names a localisation folder by the BCP 47
# tag in its own letter case and with hyphens (pt-BR, zh-Hans), which is
# what i18n/ uses, so no table maps one to the other.
#
# The directory is accepted only when all of these hold, checked in this order:
#   1. it is a directory (a link to one is accepted) that can be read and
#      searched;
#   2. an entry whose name starts with . is a regular file that is not a
#      link (.DS_Store), and is skipped;
#   3. every other entry is not a symbolic link, is a directory, is named
#      by TAG_FORM (a language, an optional script, an optional region, in
#      BCP 47's letter case), and holds macos.ftl, a regular file that is
#      not a link;
#   4. en is among them (the plist's text is the English one).
# The first refusal ends the run.
#
# usage: languages.sh <i18n directory>
# Prints the tags one per line, in byte order (for a stable log; nothing
# depends on the order). A refusal prints "languages.sh: <path>: <reason>"
# on stderr and nothing on stdout, and exits 1; exit 64 for bad usage.
# Written for the bash 3.2 that macOS ships.

set -euo pipefail
export LC_ALL=C

TAG_FORM='^[a-z]{2,3}(-[A-Z][a-z]{3})?(-[A-Z]{2})?$'

[[ $# -eq 1 && -n $1 ]] || { echo "usage: $0 <i18n directory>" >&2; exit 64; }
root=$1

refuse() {
    echo "languages.sh: $1: $2" >&2
    exit 1
}

[[ -d $root && -r $root && -x $root ]] || refuse "$root" "cannot be read"
tags=()
# The three patterns together match every name but . and ..; a pattern that
# matches nothing stays itself, which the existence test passes over.
for entry in "$root"/* "$root"/.[!.]* "$root"/..?*; do
    [[ -e $entry || -L $entry ]] || continue
    name=${entry##*/}
    if [[ $name == .* ]]; then
        [[ -f $entry && ! -L $entry ]] || refuse "$entry" "a hidden entry that is not a plain file"
        continue
    fi
    [[ ! -L $entry ]] || refuse "$entry" "a symbolic link"
    [[ -d $entry ]] || refuse "$entry" "not a directory"
    [[ $name =~ $TAG_FORM ]] || refuse "$entry" "not a language tag Garim's bundle can carry"
    [[ -f $entry/macos.ftl && ! -L $entry/macos.ftl ]] || refuse "$entry/macos.ftl" "missing or not a regular file"
    tags+=("$name")
done
english=0
for name in ${tags[@]+"${tags[@]}"}; do [[ $name != en ]] || english=1; done
((english)) || refuse "$root" "no en"
printf '%s\n' "${tags[@]}" | sort
