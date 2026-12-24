#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Prints the update manifest that sign-update.yml's `sign` job signs
# (ADR-0026, ADR-0029 section 4), in the shape of
# tests/fixtures/updater/garim-update.txt's manifest, which garim-app's
# reader accepts; scripts/test_update_manifest.sh compares the two byte for
# byte.
#
# usage: update-manifest.sh <version> <released> <min_reader> [<file> <size> <sha256> [<target> <file> <size> <sha256>]...]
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
#
# After the six arguments, each group <target> <file> <size> <sha256> adds a
# Windows Setup's table after the macOS one, in the order given: <target> is
# windows-x64 or windows-arm64, x64 first, each at most once; <file> is
# [A-Za-z0-9._-]* followed by .exe, at most 128 bytes, whose part before the
# first dot is no Windows device name (CON, PRN, AUX, NUL, COM0-9, LPT0-9, in
# any case): garim-app's is_setup_name (updater/manifest.rs), so no name is
# signed that every Windows reader refuses. <size> and <sha256> as the zip's.
# The 128-byte limit is stricter than the reader's 250 on purpose: it is the
# zip's limit, and it keeps a signed manifest with three tables within the
# 4096 bytes the reader reads.

set -euo pipefail
export LC_ALL=C # [A-Za-z] ranges by byte, not by locale

refuse() { echo "update-manifest: $1" >&2; exit 2; }

if [[ $# -gt 6 && $((($# - 6) % 4)) -ne 0 ]]; then
  refuse "a Windows group is not <target> <file> <size> <sha256>"
fi
[[ $# -eq 3 || $# -ge 6 ]] || refuse "usage: update-manifest.sh <version> <released> <min_reader> [<file> <size> <sha256>]"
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

if [[ $# -ge 6 ]]; then
  # The pattern admits ASCII only, so the length below is in bytes; with the
  # download's .part suffix the name stays under macOS's 255.
  [[ $4 =~ ^[A-Za-z0-9._-]*\.zip$ ]] || refuse "the file name is not [A-Za-z0-9._-]*.zip"
  [[ ${#4} -le 128 ]] || refuse "the file name is longer than 128 bytes"
  [[ $5 =~ ^[1-9][0-9]{0,17}$ ]] || refuse "the size is not a whole number of bytes (1 to 18 digits, no leading zero)"
  [[ $6 =~ ^[0-9a-f]{64}$ ]] || refuse "the sha256 is not 64 lower-case hex digits"
fi

# check_groups <target> <file> <size> <sha256>...: refuses the first group
# that breaks the rules in the header.
check_groups() {
  local last=0 rank
  while [[ $# -gt 0 ]]; do
    case $1 in
      windows-x64) rank=1 ;;
      windows-arm64) rank=2 ;;
      *) refuse "the target is not windows-x64 or windows-arm64" ;;
    esac
    [[ $rank -gt $last ]] || refuse "the Windows targets are not windows-x64 then windows-arm64, each once"
    last=$rank
    [[ $2 =~ ^[A-Za-z0-9._-]*\.exe$ ]] || refuse "the Setup's name is not [A-Za-z0-9._-]*.exe"
    [[ ${#2} -le 128 ]] || refuse "the Setup's name is longer than 128 bytes"
    [[ ${2%%.*} =~ ^([Cc][Oo][Nn]|[Pp][Rr][Nn]|[Aa][Uu][Xx]|[Nn][Uu][Ll]|[Cc][Oo][Mm][0-9]|[Ll][Pp][Tt][0-9])$ ]] &&
      refuse "the Setup's name before its first dot is a Windows device name"
    [[ $3 =~ ^[1-9][0-9]{0,17}$ ]] || refuse "the Setup's size is not a whole number of bytes (1 to 18 digits, no leading zero)"
    [[ $4 =~ ^[0-9a-f]{64}$ ]] || refuse "the Setup's sha256 is not 64 lower-case hex digits"
    shift 4
  done
}
check_groups "${@:7}"

printf 'format = 1\nversion = "%s"\nreleased = "%s"\nmin_reader = "%s"\n' "$1" "$2" "$3"
# The table comes last: in TOML every key after a [table] header belongs to
# that table, so a top-level key printed after it would not be top-level.
if [[ $# -ge 6 ]]; then
  printf '\n[platforms.macos-arm64]\nfile = "%s"\nsize = %s\nsha256 = "%s"\n' "$4" "$5" "$6"
fi
if [[ $# -gt 6 ]]; then
  printf '\n[platforms.%s]\nfile = "%s"\nsize = %s\nsha256 = "%s"\n' "${@:7}"
fi
