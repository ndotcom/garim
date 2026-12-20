#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints the update manifest that sign-update.yml's `sign` job signs
# (ADR-0026, ADR-0029 section 4), in the shape of
# tests/fixtures/updater/garim-update.txt's manifest, which garim-app's
# reader accepts; scripts/test_update_manifest.sh compares the two byte for
# byte.
#
# usage: update-manifest.sh <version> <released> <min_reader> [<file> <size> <sha256>]
# With the three file arguments it appends the update file's table
# (ADR-0029, section 3 (a)); without them the output is the fixture's, byte
# for byte. <file> is [A-Za-z0-9._-]* followed by .zip, at most 128 bytes
# (every such name is one the app's reader must accept; the reader's own bound
# is 250 bytes: ADR-0029, amendment of 2026-12-12), <size> 1 to 18 digits
# with no leading zero (a TOML integer below i64's maximum), <sha256> 64
# lower-case hex digits.
# <version> and <min_reader> are x.y.z of digits with no leading zero and no
# suffix, <min_reader> not above <version>; <released> is YYYY-MM-DD (shape
# only: the job passes the UTC day it signs). Fields above what the reader
# holds (u32) are not refused here. Exit 0 with the manifest on stdout;
# 2, with nothing on stdout and one line on stderr, for anything else.

set -euo pipefail
export LC_ALL=C # [A-Za-z] ranges by byte, not by locale

refuse() { echo "update-manifest: $1" >&2; exit 2; }

[[ $# -eq 3 || $# -eq 6 ]] || refuse "usage: update-manifest.sh <version> <released> <min_reader> [<file> <size> <sha256>]"
semver='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$'
[[ $1 =~ $semver ]] || refuse "the version is not x.y.z"
version=("${BASH_REMATCH[@]:1}")
[[ $2 =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}$ ]] || refuse "the date is not YYYY-MM-DD"
[[ $3 =~ $semver ]] || refuse "min_reader is not x.y.z"
reader=("${BASH_REMATCH[@]:1}")

# Field by field; numbers without leading zeros compare by length, then as
# strings, so no field overflows shell arithmetic.
for i in 0 1 2; do
  v=${version[i]} r=${reader[i]}
  [[ $r == "$v" ]] && continue
  if [[ ${#r} -lt ${#v} || (${#r} -eq ${#v} && $r < $v) ]]; then break; fi
  refuse "min_reader $3 is above the version $1"
done

if [[ $# -eq 6 ]]; then
  # The pattern admits ASCII only, so the length below is in bytes; with the
  # download's .part suffix the name stays under macOS's 255.
  [[ $4 =~ ^[A-Za-z0-9._-]*\.zip$ ]] || refuse "the file name is not [A-Za-z0-9._-]*.zip"
  [[ ${#4} -le 128 ]] || refuse "the file name is longer than 128 bytes"
  [[ $5 =~ ^[1-9][0-9]{0,17}$ ]] || refuse "the size is not a whole number of bytes (1 to 18 digits, no leading zero)"
  [[ $6 =~ ^[0-9a-f]{64}$ ]] || refuse "the sha256 is not 64 lower-case hex digits"
fi

printf 'format = 1\nversion = "%s"\nreleased = "%s"\nmin_reader = "%s"\n' "$1" "$2" "$3"
# The table comes last: in TOML every key after a [table] header belongs to
# that table, so a top-level key printed after it would not be top-level.
if [[ $# -eq 6 ]]; then
  printf '\n[platforms.macos-arm64]\nfile = "%s"\nsize = %s\nsha256 = "%s"\n' "$4" "$5" "$6"
fi
