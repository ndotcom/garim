#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for update-manifest.sh. The accepted case must print, byte for byte,
# the manifest of tests/fixtures/updater/garim-update.txt (its lines after
# the four signature lines), which garim-app's reader accepts; each refused
# case must exit 2 and print nothing on stdout.
# Usage: bash scripts/test_update_manifest.sh
set -u
HERE="$(cd "$(dirname "$0")" && pwd)"
S="$HERE/update-manifest.sh"
ROOT="$(cd "$HERE/.." && pwd)"
# An explicit template, because macOS mktemp ignores TMPDIR without one.
T=$(mktemp -d "${TMPDIR:-/tmp}/update-manifest.XXXXXX")
trap 'rm -rf "$T"' EXIT
passed=0
failed=0

pass() { passed=$((passed + 1)); echo "PASS $1"; }
fail() { failed=$((failed + 1)); echo "FAIL $1"; sed 's/^/    /' "$T/err"; }
# run <args...>: the script's stdout in $T/out, stderr in $T/err, status in $got.
run() { bash "$S" "$@" >"$T/out" 2>"$T/err"; got=$?; }

tail -n +5 "$ROOT/tests/fixtures/updater/garim-update.txt" >"$T/want"
run 0.1.1 2026-12-08 0.1.0
if [ "$got" -ne 0 ]; then fail "the fixture's values: want exit 0, got $got"
elif ! cmp -s "$T/out" "$T/want"; then fail "the fixture's values: output differs from the fixture's manifest"
else pass "the fixture's values give the fixture's manifest"; fi

# accepted <label> <args...>: exit 0.
accepted() {
  local label=$1
  shift
  run "$@"
  if [ "$got" -eq 0 ]; then pass "$label"; else fail "$label: want exit 0, got $got"; fi
}
accepted "min_reader equal to version" 0.1.1 2026-12-08 0.1.1
accepted "min_reader below in a lower field" 0.2.0 2026-12-08 0.1.9
accepted "min_reader below with a shorter field" 0.10.0 2026-12-08 0.9.9

# refused <label> <args...>: exit 2, nothing on stdout, one line on stderr.
refused() {
  local label=$1
  shift
  run "$@"
  if [ "$got" -ne 2 ]; then fail "$label: want exit 2, got $got"
  elif [ -s "$T/out" ]; then fail "$label: printed on stdout"
  elif [ "$(wc -l <"$T/err")" -ne 1 ]; then fail "$label: not one line on stderr"
  else pass "$label refused"; fi
}
refused "no argument"
refused "two arguments" 0.1.1 2026-12-08
refused "four arguments" 0.1.1 2026-12-08 0.1.0 x
refused "a pre-release version" 0.1.1-rc.1 2026-12-08 0.1.0
refused "a leading zero" 0.01.1 2026-12-08 0.1.0
refused "two fields" 0.1 2026-12-08 0.1
refused "a v prefix" v0.1.1 2026-12-08 0.1.0
refused "a version with a newline" $'0.1.1\n' 2026-12-08 0.1.0
refused "a version with a trailing space" '0.1.1 ' 2026-12-08 0.1.0
refused "a version with a tab" $'0.1.1\t' 2026-12-08 0.1.0
refused "an empty version" '' 2026-12-08 0.1.0
refused "an empty date" 0.1.1 '' 0.1.0
refused "an empty min_reader" 0.1.1 2026-12-08 ''
refused "a date with a newline" 0.1.1 $'2026-12-08\n' 0.1.0
refused "a short day" 0.1.1 2026-12-8 0.1.0
refused "a date with a time" 0.1.1 2026-12-08T00:00 0.1.0
refused "a min_reader not three numbers" 0.1.1 2026-12-08 0.1
refused "min_reader above version (patch)" 0.1.1 2026-12-08 0.1.2
refused "min_reader above version (major)" 0.9.9 2026-12-08 1.0.0
refused "min_reader above version (longer field)" 0.2.9 2026-12-08 0.10.0

echo "update-manifest tests: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
