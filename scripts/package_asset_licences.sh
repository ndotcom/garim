#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Copies the licence and notice files of the bundled assets into a release
# directory, at their repository paths (the paths THIRD_PARTY.md cites).
# Apache-2.0 section 4(a) and OFL-1.1 condition 2 ask for the licence text to
# travel with every copy. Used by release.yml's Package step.
#
#   package_asset_licences.sh DEST     (run from the repository root)
#
# Every file under assets/ whose name matches, ignoring case, LICEN[CS]E*,
# COPYING*, OFL* or NOTICE* is copied to DEST/<same path>. The script fails if
# a file known to be required is missing under assets/ or did not land in
# DEST, so a rename cannot empty the set silently, and if a symbolic link has
# such a name (it would otherwise be skipped). GNU find, BSD find (macOS) and
# Git Bash.
set -euo pipefail
if [ $# -ne 1 ]; then echo "usage: $0 DEST" >&2; exit 2; fi
dest=$1
me=package_asset_licences
names=(\( -iname 'LICEN[CS]E*' -o -iname 'COPYING*' -o -iname 'OFL*' -o -iname 'NOTICE*' \))

if [ ! -d assets ]; then
  echo "$me: no assets/ directory here; run from the repository root" >&2
  exit 1
fi

links=$(find assets -type l "${names[@]}" -print)
if [ -n "$links" ]; then
  echo "$me: licence files must be regular files, not symbolic links: $links" >&2
  exit 1
fi

find assets -type f "${names[@]}" -exec sh -c '
    dest=$1; shift
    for f do mkdir -p "$dest/$(dirname "$f")" && cp "$f" "$dest/$f" || exit 1; done
  ' sh "$dest" {} +

for f in assets/fonts/pretendard/OFL.txt assets/covers/emoji/LICENSE \
  assets/covers/emoji/LICENSE-2.0.txt assets/covers/health-mask/LICENSE \
  assets/covers/health-mask/LICENSE-2.0.txt assets/icons/LICENSE; do
  if [ ! -f "$f" ] || [ ! -f "$dest/$f" ]; then
    echo "$me: required licence file $f was not found under assets/ or not copied" >&2
    exit 1
  fi
done
