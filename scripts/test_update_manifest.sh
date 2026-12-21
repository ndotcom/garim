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

# The form with Windows groups. tests/fixtures/updater/garim-update-two-tables-unsigned.txt
# is the script's output, unsigned, made by:
#   bash scripts/update-manifest.sh 0.1.1 2026-12-08 0.1.0 \
#     Garim-0.1.1-macos-arm64.zip 12345678 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef \
#     windows-x64 Garim-0.1.1-windows-x64-setup.exe 23456789 fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210
mac=(0.1.1 2026-12-08 0.1.0 Garim-0.1.1-macos-arm64.zip 12345678 "$hex")
xeh=fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210
run "${mac[@]}" windows-x64 Garim-0.1.1-windows-x64-setup.exe 23456789 "$xeh"
if [ "$got" -ne 0 ]; then fail "two tables: want exit 0, got $got"
elif ! cmp -s "$T/out" "$ROOT/tests/fixtures/updater/garim-update-two-tables-unsigned.txt"; then fail "two tables: output differs from the fixture"
else pass "a windows-x64 group gives the two-table fixture"; fi
# Two copies, because the fuzz target reads only fuzz/seeds/update_manifest
# and the reader's tests read only tests/fixtures/updater; they must not drift.
if cmp -s "$ROOT/fuzz/seeds/update_manifest/two-tables-good" "$ROOT/tests/fixtures/updater/garim-update-two-tables-unsigned.txt"; then
  pass "the fuzz seed two-tables-good equals the two-table fixture"
else : >"$T/err"; fail "the fuzz seed two-tables-good differs from the two-table fixture"; fi

{
  cat "$T/want6"
  printf '\n[platforms.windows-x64]\nfile = "x.exe"\nsize = 2\nsha256 = "%s"\n' "$hex"
  printf '\n[platforms.windows-arm64]\nfile = "a.exe"\nsize = 3\nsha256 = "%s"\n' "$xeh"
} >"$T/want3"
run "${mac[@]}" windows-x64 x.exe 2 "$hex" windows-arm64 a.exe 3 "$xeh"
if [ "$got" -ne 0 ]; then fail "three tables: want exit 0, got $got"
elif ! cmp -s "$T/out" "$T/want3"; then fail "three tables: output differs (macOS, then the groups in the order given)"
else pass "two groups give three tables in the order given"; fi
accepted "a windows-arm64 group alone" "${mac[@]}" windows-arm64 a.exe 3 "$xeh"

# The workflow refuses a signed file above 4096 bytes (sign-update.yml);
# three 128-byte names with 18-digit sizes leave room for minisign's
# four-line signature block (under 400 bytes, manifest.rs MAX_BODY).
exe128=$(printf 'a%.0s' {1..124}).exe
exe129=$(printf 'a%.0s' {1..125}).exe
big=999999999999999999
run 0.1.1 2026-12-08 0.1.0 "$long128" "$big" "$hex" windows-x64 "$exe128" "$big" "$hex" windows-arm64 "$exe128" "$big" "$hex"
if [ "$got" -ne 0 ]; then fail "three 128-byte names: want exit 0, got $got"
elif [ "$(wc -c <"$T/out")" -gt $((4096 - 400)) ]; then fail "three 128-byte names: $(wc -c <"$T/out") bytes leave no 400 for the signature"
else pass "three 128-byte names fit in 4096 bytes with the signature"; fi

accepted "a Windows name of 128 bytes" "${mac[@]}" windows-x64 "$exe128" 1 "$hex"
refused "a Windows name of 129 bytes" "${mac[@]}" windows-x64 "$exe129" 1 "$hex"
refused "an unknown target" "${mac[@]}" windows-x86 a.exe 1 "$hex"
refused "a macos-arm64 group" "${mac[@]}" macos-arm64 a.exe 1 "$hex"
refused "windows-arm64 before windows-x64" "${mac[@]}" windows-arm64 a.exe 1 "$hex" windows-x64 x.exe 1 "$hex"
refused "windows-x64 twice" "${mac[@]}" windows-x64 a.exe 1 "$hex" windows-x64 x.exe 1 "$hex"
refused "windows-arm64 twice" "${mac[@]}" windows-arm64 a.exe 1 "$hex" windows-arm64 x.exe 1 "$hex"
refused "a .zip for Windows" "${mac[@]}" windows-x64 a.zip 1 "$hex"
refused "a group of three" "${mac[@]}" windows-x64 a.exe 1
if [ "$(cat "$T/err")" = "update-manifest: a Windows group is not <target> <file> <size> <sha256>" ]; then
  pass "a group of three names the short group on stderr"
else fail "a group of three: stderr is not the short group's line"; fi
refused "a whole group then one more" "${mac[@]}" windows-x64 a.exe 1 "$hex" windows-arm64
refused "a Windows name with a slash" "${mac[@]}" windows-x64 a/b.exe 1 "$hex"
refused "a Windows size of zero" "${mac[@]}" windows-x64 a.exe 0 "$hex"
refused "a Windows sha256 in upper case" "${mac[@]}" windows-x64 a.exe 1 "$(tr a-f A-F <<<"$hex")"
refused "a bad zip name beside a group" 0.1.1 2026-12-08 0.1.0 a.ZIP 1 "$hex" windows-x64 a.exe 1 "$hex"
refused "a group without the macOS table" 0.1.1 2026-12-08 0.1.0 windows-x64 a.exe 1 "$hex"
if [ "$(cat "$T/err")" = "update-manifest: a Windows group is not <target> <file> <size> <sha256>" ]; then
  pass "a group without the macOS table names the short group on stderr"
else fail "a group without the macOS table: stderr is not the short group's line"; fi

# The Windows size, as the zip's. A 19-digit size is above i64's maximum:
# the TOML parser then refuses the WHOLE document, so every reader, macOS
# included, would find the manifest malformed.
accepted "a Windows size of 18 digits" "${mac[@]}" windows-x64 a.exe 999999999999999999 "$hex"
refused "a Windows size of 19 digits" "${mac[@]}" windows-x64 a.exe 1000000000000000000 "$hex"
refused "a Windows size with a leading zero" "${mac[@]}" windows-x64 a.exe 012 "$hex"
refused "a negative Windows size" "${mac[@]}" windows-x64 a.exe -1 "$hex"
refused "an empty Windows size" "${mac[@]}" windows-x64 a.exe '' "$hex"
refused "a Windows size with a newline" "${mac[@]}" windows-x64 a.exe $'1\n' "$hex"

# The Windows name's characters and ending, and the target's spelling.
refused "a Windows name with a space" "${mac[@]}" windows-x64 'a b.exe' 1 "$hex"
refused "a Windows name with a quote" "${mac[@]}" windows-x64 'a".exe' 1 "$hex"
refused "a Windows name with a newline" "${mac[@]}" windows-x64 $'a.exe\n' 1 "$hex"
refused "a Windows name with a backslash" "${mac[@]}" windows-x64 'a\b.exe' 1 "$hex"
refused "a non-ASCII Windows name" "${mac[@]}" windows-x64 é.exe 1 "$hex"
refused "an empty Windows name" "${mac[@]}" windows-x64 '' 1 "$hex"
refused "a Windows name exe with no dot" "${mac[@]}" windows-x64 exe 1 "$hex"
refused "a Windows name aexe with no dot" "${mac[@]}" windows-x64 aexe 1 "$hex"
refused "a target with a trailing space" "${mac[@]}" 'windows-x64 ' a.exe 1 "$hex"
refused "a target with a newline" "${mac[@]}" $'windows-x64\n' a.exe 1 "$hex"

# The Windows hash.
refused "a 63-digit Windows sha256" "${mac[@]}" windows-x64 a.exe 1 "${hex:1}"
refused "a 65-digit Windows sha256" "${mac[@]}" windows-x64 a.exe 1 "${hex}0"
refused "a Windows sha256 with a newline" "${mac[@]}" windows-x64 a.exe 1 "$hex"$'\n'
refused "an empty Windows sha256" "${mac[@]}" windows-x64 a.exe 1 ''

# Each line of setup-names.txt is "<name> accept|refuse": the verdict of
# garim-app's is_setup_name, which this script must give too.
names="$ROOT/tests/fixtures/updater/setup-names.txt"
if LC_ALL=C grep -q $'\r' "$names" || [ "$(tail -c 1 "$names" | od -An -c | tr -d ' ')" != '\n' ]; then
  : >"$T/err"; fail "setup-names.txt: not LF with a final LF"
fi
cases=0
while read -r name word extra; do
  cases=$((cases + 1))
  run "${mac[@]}" windows-x64 "$name" 1 "$hex"
  case "$word${extra:+ x}" in
    accept) want=0 ;;
    refuse) want=2 ;;
    *) : >"$T/err"; fail "setup-names.txt line $cases: not '<name> accept|refuse'"; continue ;;
  esac
  if [ "$got" -ne "$want" ]; then fail "setup name $name: want $word, got exit $got"
  elif [ "$want" -eq 2 ] && [ -s "$T/out" ]; then fail "setup name $name: refused but printed on stdout"
  else pass "setup name $name: $word"; fi
done <"$names"
[ "$cases" -ge 20 ] || { : >"$T/err"; fail "setup-names.txt: only $cases cases read"; }

echo "update-manifest tests: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
