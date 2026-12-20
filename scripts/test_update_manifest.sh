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

hex=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
cat >"$T/want6" <<'EOF'
format = 1
version = "0.1.1"
released = "2026-12-08"
min_reader = "0.1.0"

[platforms.macos-arm64]
file = "Garim-0.1.1-macos-arm64.zip"
size = 12345678
sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
EOF
run 0.1.1 2026-12-08 0.1.0 Garim-0.1.1-macos-arm64.zip 12345678 "$hex"
if [ "$got" -ne 0 ]; then fail "the update file's values: want exit 0, got $got"
elif ! cmp -s "$T/out" "$T/want6"; then fail "the update file's values: output differs from the manifest with its table"
elif ! head -n 4 "$T/out" | cmp -s - "$T/want"; then fail "the update file's values: the first four lines are not the fixture's manifest"
else pass "the update file's values give the manifest with its table"; fi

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
accepted "a size of one byte" 0.1.1 2026-12-08 0.1.0 a.zip 1 "$hex"
accepted "a size of 18 digits" 0.1.1 2026-12-08 0.1.0 a.zip 999999999999999999 "$hex"
accepted "a name of dots, dashes and underscores ending in .zip" 0.1.1 2026-12-08 0.1.0 a_b-c.D9.zip 1 "$hex"
accepted "a bare .zip, as the app's reader accepts it" 0.1.1 2026-12-08 0.1.0 .zip 1 "$hex"
long128=$(printf 'a%.0s' {1..124}).zip
long129=$(printf 'a%.0s' {1..125}).zip
[ "${#long128}" -eq 128 ] && [ "${#long129}" -eq 129 ] || fail "the long names are not 128 and 129 bytes"
accepted "a file name of 128 bytes" 0.1.1 2026-12-08 0.1.0 "$long128" 1 "$hex"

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
refused "five arguments" 0.1.1 2026-12-08 0.1.0 a.zip 1
refused "seven arguments" 0.1.1 2026-12-08 0.1.0 a.zip 1 "$hex" x
refused "a file name with a slash" 0.1.1 2026-12-08 0.1.0 a/b.zip 1 "$hex"
refused "a file name with a space" 0.1.1 2026-12-08 0.1.0 'a b.zip' 1 "$hex"
refused "a file name with a quote" 0.1.1 2026-12-08 0.1.0 'a".zip' 1 "$hex"
refused "a file name with a newline" 0.1.1 2026-12-08 0.1.0 $'a.zip\n' 1 "$hex"
refused "an empty file name" 0.1.1 2026-12-08 0.1.0 '' 1 "$hex"
refused "a non-ASCII file name" 0.1.1 2026-12-08 0.1.0 é.zip 1 "$hex"
refused "a file name of one dot" 0.1.1 2026-12-08 0.1.0 . 1 "$hex"
refused "a file name of two dots" 0.1.1 2026-12-08 0.1.0 .. 1 "$hex"
refused "the update directory's entry new as the file name" 0.1.1 2026-12-08 0.1.0 new 1 "$hex"
refused "the update directory's entry old as the file name" 0.1.1 2026-12-08 0.1.0 old 1 "$hex"
refused "the update directory's entry refused as the file name" 0.1.1 2026-12-08 0.1.0 refused 1 "$hex"
refused "a file name ending in .part" 0.1.1 2026-12-08 0.1.0 a.zip.part 1 "$hex"
refused "an upper-case .ZIP" 0.1.1 2026-12-08 0.1.0 a.ZIP 1 "$hex"
refused "a file name with no dot before zip" 0.1.1 2026-12-08 0.1.0 zip 1 "$hex"
refused "a file name with a letter, not a dot, before zip" 0.1.1 2026-12-08 0.1.0 azip 1 "$hex"
refused "a file name of 129 bytes" 0.1.1 2026-12-08 0.1.0 "$long129" 1 "$hex"
refused "a size of zero" 0.1.1 2026-12-08 0.1.0 a.zip 0 "$hex"
refused "a size with a leading zero" 0.1.1 2026-12-08 0.1.0 a.zip 012 "$hex"
refused "a negative size" 0.1.1 2026-12-08 0.1.0 a.zip -1 "$hex"
refused "a size of 19 digits" 0.1.1 2026-12-08 0.1.0 a.zip 1000000000000000000 "$hex"
refused "a size with a unit" 0.1.1 2026-12-08 0.1.0 a.zip 12MB "$hex"
refused "a size with a newline" 0.1.1 2026-12-08 0.1.0 a.zip $'1\n' "$hex"
refused "an empty size" 0.1.1 2026-12-08 0.1.0 a.zip '' "$hex"
refused "an upper-case sha256" 0.1.1 2026-12-08 0.1.0 a.zip 1 "$(tr a-f A-F <<<"$hex")"
refused "a 63-digit sha256" 0.1.1 2026-12-08 0.1.0 a.zip 1 "${hex:1}"
refused "a 65-digit sha256" 0.1.1 2026-12-08 0.1.0 a.zip 1 "${hex}0"
refused "a sha256 with a sha256: prefix" 0.1.1 2026-12-08 0.1.0 a.zip 1 "sha256:$hex"
refused "a sha256 with a newline" 0.1.1 2026-12-08 0.1.0 a.zip 1 "$hex"$'\n'
refused "an empty sha256" 0.1.1 2026-12-08 0.1.0 a.zip 1 ''
refused "six arguments with a pre-release version" 0.1.1-rc.1 2026-12-08 0.1.0 a.zip 1 "$hex"

echo "update-manifest tests: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
