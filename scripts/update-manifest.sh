#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints the update manifest that release.yml's `sign` job signs (ADR-0026),
# in the shape of tests/fixtures/updater/garim-update.txt's manifest, which
# garim-app's reader accepts; scripts/test_update_manifest.sh compares the
# two byte for byte.
#
# usage: update-manifest.sh <version> <released> <min_reader>
# <version> and <min_reader> are x.y.z of digits with no leading zero and no
# suffix, <min_reader> not above <version>; <released> is YYYY-MM-DD (shape
# only: the job passes the UTC day it signs). Fields above what the reader
# holds (u32) are not refused here. Exit 0 with the four lines on stdout;
# 2, with nothing on stdout and one line on stderr, for anything else.

set -euo pipefail

refuse() { echo "update-manifest: $1" >&2; exit 2; }

[[ $# -eq 3 ]] || refuse "usage: update-manifest.sh <version> <released> <min_reader>"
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

printf 'format = 1\nversion = "%s"\nreleased = "%s"\nmin_reader = "%s"\n' "$1" "$2" "$3"
