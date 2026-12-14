#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for package_asset_licences.sh. Each case builds an assets/ tree under
# a temporary root, runs the script from there and states the exit status and
# the files that must (or must not) land in DEST; the last case runs it from
# the repository root against the real assets/.
# Usage: bash scripts/test_package_asset_licences.sh
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
S="$HERE/package_asset_licences.sh"
ROOT="$(cd "$HERE/.." && pwd)"
# An explicit template, because macOS mktemp ignores TMPDIR without one.
T=$(mktemp -d "${TMPDIR:-/tmp}/package-asset-licences.XXXXXX")
trap 'rm -rf "$T"' EXIT
REQUIRED="assets/fonts/pretendard/OFL.txt assets/covers/emoji/LICENSE assets/covers/emoji/LICENSE-2.0.txt
  assets/covers/health-mask/LICENSE assets/covers/health-mask/LICENSE-2.0.txt assets/icons/LICENSE"
passed=0
failed=0

fail() { failed=$((failed + 1)); echo "FAIL $1"; sed 's/^/    /' "$T/out"; }
# tree <dir>: copies of the required files at their repository paths.
tree() {
  local f
  for f in $REQUIRED; do mkdir -p "$1/$(dirname "$f")"; cp "$ROOT/$f" "$1/$f"; done
}
# run <dir> <dest>: the script run from <dir>, output in $T/out, status in $got.
run() { (cd "$1" && bash "$S" "$2") >"$T/out" 2>&1; got=$?; }
# landed <label> <dest> <file...>: every file is in <dest> at its path.
landed() {
  local label=$1 dest=$2 f
  shift 2
  for f in "$@"; do
    if [ ! -f "$dest/$f" ]; then fail "$label: $f not in DEST"; return; fi
  done
  passed=$((passed + 1)); echo "PASS $label"
}

d="$T/c1"; tree "$d"; run "$d" "$T/o1"
if [ "$got" -ne 0 ]; then fail "1 the required files: want exit 0, got $got"
else landed "1 the required files land at their paths" "$T/o1" $REQUIRED; fi

for f in $REQUIRED; do
  d="$T/c2-$(echo "$f" | tr / -)"; tree "$d"; rm "$d/$f"; run "$d" "$d.out"
  if [ "$got" -eq 0 ]; then fail "2 $f left out: want non-zero exit, got 0"
  elif ! grep -qF -- "$f" "$T/out"; then fail "2 $f left out: output does not name it"
  else passed=$((passed + 1)); echo "PASS 2 $f left out fails and names it"; fi
done

d="$T/c3"; tree "$d"; mkdir -p "$d/assets/new thing" "$d/assets/other"
: >"$d/assets/other/NOTICE"; : >"$d/assets/other/COPYING"
: >"$d/assets/other/LICENCE.md"; : >"$d/assets/other/ofl.txt"; : >"$d/assets/other/OFL-FAQ.txt"
: >"$d/assets/new thing/LICENSE for art.txt"; : >"$d/assets/new thing/license.txt"
: >"$d/assets/new thing/README.md"
run "$d" "$T/o3"
if [ "$got" -ne 0 ]; then fail "3 space and lowercase: want exit 0, got $got"
elif [ -e "$T/o3/assets/new thing/README.md" ]; then fail "3 README.md was copied"
else landed "3 every pattern, a name with a space and lowercase names are copied" "$T/o3" \
  "assets/new thing/LICENSE for art.txt" "assets/new thing/license.txt" \
  assets/other/NOTICE assets/other/COPYING assets/other/LICENCE.md assets/other/ofl.txt assets/other/OFL-FAQ.txt; fi

run "$ROOT" "$T/o4"
if [ "$got" -ne 0 ]; then fail "4 repository root: want exit 0, got $got"
else landed "4 from the repository root" "$T/o4" $REQUIRED; fi

# refused <label> <string the output must contain>: the last run failed for it.
refused() {
  if [ "$got" -eq 0 ]; then fail "$1: want non-zero exit, got 0"
  elif ! grep -qF -- "$2" "$T/out"; then fail "$1: output lacks '$2'"
  else passed=$((passed + 1)); echo "PASS $1"; fi
}

d="$T/c5"; mkdir -p "$d/assets"; tree "$T/o5"; run "$d" "$T/o5"
refused "5 stale copies in DEST do not stand in for missing sources" "assets/fonts/pretendard/OFL.txt"

d="$T/c6"; tree "$d"; mkdir -p "$d/assets/linked"
ln -s ../fonts/pretendard/OFL.txt "$d/assets/linked/LICENSE"; run "$d" "$T/o6"
refused "6 a symbolic link named like a licence fails and is named" "assets/linked/LICENSE"

d="$T/c7"; mkdir -p "$d"; run "$d" "$T/o7"
refused "7 no assets/ directory" "no assets/ directory"

echo "$passed passed, $failed failed"
[ "$failed" -eq 0 ]
