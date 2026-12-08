#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Makes the disk image Garim is given out in: a compressed (UDZO), HFS+
# volume holding Garim.app and a symbolic link to /Applications, the layout
# Zed (script/bundle-mac at 27836118) and Alacritty (Makefile at 966f93a3)
# ship. The image is not signed here; scripts/release.sh signs and notarises
# it.
#
# usage: scripts/make-dmg.sh <Garim.app> <out.dmg> <volume name>
#
# `hdiutil create` sometimes fails with "Resource busy" on hosted runners
# (create-dmg/create-dmg#143 and #190, servo/servo#31000). Like create-dmg
# (create-dmg L34, L49-86 at a2b71d0fda6d0df2a86dc7f67082d4d73e84c59f), it is
# tried again only on that message, with a growing wait (2, 4, 8 s); Servo
# (python/servo/package_commands.py L346-353 at
# b895a4eb8799af2c8c54b133215cc2bf668e0f47) retries any failure three
# times. Four attempts at most, each logged; nothing else is retried, and
# the partial image of a failed attempt, in this script's own directory, is
# removed before the next. Never -ov.
#
# Exit status: 64 bad usage or a refused argument (nothing is made); 1 a
# failed step, or an output that appeared during the run (it is left as it
# is). An existing output is never overwritten. The image is made in a
# directory under $TMPDIR, removed on exit, and moved to <out.dmg> last.

set -euo pipefail

ATTEMPTS=4

refuse() {
    echo "make-dmg: $*" >&2
    exit 64
}

# create_image: hdiutil create into $stage/image.dmg, tried again on
# "Resource busy". Its output goes to a file in $stage and is read from
# there: create-dmg (L64 at the commit above) warns that hdiutil read
# through a pipe can wait for ever on a helper holding the pipe open.
create_image() {
    local attempt=1 log=$stage/create.log
    while true; do
        if hdiutil create -volname "$volume" -srcfolder "$stage/root" -fs HFS+ -format UDZO \
            "$stage/image.dmg" >"$log" 2>&1; then
            cat "$log"
            return 0
        fi
        cat "$log" >&2
        grep -q 'Resource busy' "$log" && ((attempt < ATTEMPTS)) || return 1
        rm -f "$stage/image.dmg"
        echo "make-dmg: hdiutil create: Resource busy (attempt $attempt of $ATTEMPTS); trying again in $((2 ** attempt)) s" >&2
        sleep $((2 ** attempt))
        attempt=$((attempt + 1))
    done
}

appeared() {
    echo "make-dmg: $out appeared during the run; it was not overwritten and nothing was made" >&2
    exit 1
}

[[ $# -eq 3 ]] || refuse "usage: $0 <Garim.app> <out.dmg> <volume name>"
app=${1%/}
out=$2
volume=$3
[[ $(basename "$app") == Garim.app && -d $app && -d $app/Contents ]] || refuse "not a Garim.app: $app"
[[ $out == *.dmg && -d $(dirname "$out") ]] || refuse "the output must end in .dmg in an existing directory: $out"
[[ ! -e $out && ! -L $out ]] || refuse "$out exists; it is not overwritten"
[[ $volume =~ ^[A-Za-z0-9][A-Za-z0-9\ ._-]*$ ]] || refuse "not a usable volume name: '$volume'"

stage=$(mktemp -d "${TMPDIR:-/tmp}/garim-dmg.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/root"
ditto "$app" "$stage/root/Garim.app"
ln -s /Applications "$stage/root/Applications"
create_image || {
    echo "make-dmg: hdiutil create failed" >&2
    exit 1
}
hdiutil verify "$stage/image.dmg"
size=$(stat -f %z "$stage/image.dmg")
[[ ! -e $out && ! -L $out ]] || appeared
# mv -n leaves an output that appeared after the line above as it is (and
# exits 0); a move that fails for another reason shows its own error.
mv -n "$stage/image.dmg" "$out" || {
    echo "make-dmg: the image could not be moved to $out" >&2
    exit 1
}
[[ ! -e $stage/image.dmg && -f $out && ! -L $out && $(stat -f %z "$out") == "$size" ]] || appeared
echo "make-dmg: made $(basename "$out")"
