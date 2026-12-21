#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for check-draft.sh, one case per name. Each refused case asserts the
# exit code and the stderr line; exit 2 also asserts nothing on stdout.
# Deterministic: no network, no clock; everything lives in one temporary
# directory removed on exit.
# Usage: bash scripts/test_check_draft.sh
set -u
export LC_ALL=C
HERE="$(cd "$(dirname "$0")" && pwd)"
S="$HERE/check-draft.sh"
# An explicit template, because macOS mktemp ignores TMPDIR without one.
T=$(mktemp -d "${TMPDIR:-/tmp}/check-draft.XXXXXX")
trap 'rm -rf "$T"' EXIT
passed=0
failed=0

pass() { passed=$((passed + 1)); echo "PASS $1"; }
fail() { failed=$((failed + 1)); echo "FAIL $1"; sed 's/^/    err: /' "$T/err"; sed 's/^/    out: /' "$T/out"; }
# run <args...>: the script's stdout in $T/out, stderr in $T/err, status in $got.
# $RUN_PATH, when set, is the script's PATH alone; $BASH is run by its path.
run() { PATH="${RUN_PATH:-$PATH}" "$BASH" "$S" "$@" >"$T/out" 2>"$T/err"; got=$?; }

# accepted <label> <want stdout> <args...>: exit 0, stdout exactly <want>, stderr empty.
accepted() {
  local label=$1 want=$2
  shift 2
  run "$@"
  if [ "$got" -ne 0 ]; then fail "$label: want exit 0, got $got"
  elif [ "$(cat "$T/out")" != "$want" ]; then fail "$label: stdout differs; want:"$'\n'"$want"
  elif [ -s "$T/err" ]; then fail "$label: printed on stderr"
  else pass "$label"; fi
}
# refused <label> <code> <line> <args...>: exit <code>, stderr exactly the one
# line <line>, nothing on stdout.
refused() {
  local label=$1 code=$2 line=$3
  shift 3
  run "$@"
  if [ "$got" -ne "$code" ]; then fail "$label: want exit $code, got $got"
  elif [ -s "$T/out" ]; then fail "$label: printed on stdout"
  elif [ "$(cat "$T/err")" != "$line" ]; then fail "$label: want the stderr line: $line"
  else pass "$label"; fi
}
# refused_with <label> <line> <args...>: exit 1, nothing on stdout, <line>
# among the stderr lines, every stderr line starting "check-draft: ".
refused_with() {
  local label=$1 line=$2
  shift 2
  run "$@"
  if [ "$got" -ne 1 ]; then fail "$label: want exit 1, got $got"
  elif [ -s "$T/out" ]; then fail "$label: printed on stdout"
  elif ! grep -Fxq -- "$line" "$T/err"; then fail "$label: want among the stderr lines: $line"
  elif grep -vq '^check-draft: ' "$T/err"; then fail "$label: a stderr line without the prefix"
  else pass "$label"; fi
}

# The test's own hash, by the tool this system has.
hash_of() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum <"$1"; else shasum -a 256 <"$1"; fi | cut -c1-64
}

V=0.0.8
L1="$T/one" L2="$T/two" L3="$T/three"
printf 'macos-arm64\n' >"$L1"
printf 'macos-arm64\nwindows-x64\n' >"$L2"
printf 'macos-arm64\nwindows-x64\nwindows-arm64\n' >"$L3"
MAC="Garim-$V-macos-arm64.dmg
Garim-$V-macos-arm64.dmg.sha256
Garim-$V-macos-arm64.zip
Garim-$V-macos-arm64.zip.sha256"
X64="garim-$V-windows-x64-setup.exe
garim-$V-windows-x64-setup.exe.sha256"
ARM="garim-$V-windows-arm64-setup.exe
garim-$V-windows-arm64-setup.exe.sha256"

# ---- names
accepted names_one_target "$MAC" names "$V" "$L1"
accepted names_two_targets "$MAC"$'\n'"$X64" names "$V" "$L2"
accepted names_three_targets "$MAC"$'\n'"$X64"$'\n'"$ARM" names "$V" "$L3"
list() { printf '%b' "$2" >"$T/$1"; }
list order 'macos-arm64\nwindows-arm64\nwindows-x64\n'
refused names_list_out_of_order_exit_2 2 "check-draft: the list $T/order has windows-x64 out of order (macos-arm64, windows-x64, windows-arm64)" names "$V" "$T/order"
list dup 'macos-arm64\nwindows-x64\nwindows-x64\n'
refused names_list_duplicate_exit_2 2 "check-draft: the list $T/dup names windows-x64 twice" names "$V" "$T/dup"
list unknown 'macos-arm64\nlinux-x64\n'
refused names_list_unknown_exit_2 2 "check-draft: the list $T/unknown names an unknown target 'linux-x64'" names "$V" "$T/unknown"
list nomac 'windows-x64\n'
refused names_list_without_macos_exit_2 2 "check-draft: the list $T/nomac does not name macos-arm64" names "$V" "$T/nomac"
list empty ''
refused names_list_empty_exit_2 2 "check-draft: the list $T/empty does not name macos-arm64" names "$V" "$T/empty"
list crlf 'macos-arm64\r\nwindows-x64\r\n'
refused names_list_crlf_exit_2 2 "check-draft: the list $T/crlf has a carriage return" names "$V" "$T/crlf"
list nolf 'macos-arm64\nwindows-x64'
refused names_list_no_final_lf_exit_2 2 "check-draft: the list $T/nolf does not end with a line feed" names "$V" "$T/nolf"
list blank 'macos-arm64\n\nwindows-x64\n'
refused names_list_blank_line_exit_2 2 "check-draft: the list $T/blank has a blank line" names "$V" "$T/blank"
refused names_list_missing_exit_2 2 "check-draft: the list $T/absent cannot be read" names "$V" "$T/absent"
refused names_version_with_v_exit_2 2 "check-draft: the version 'v0.0.8' is not x.y.z (digits, no leading zero)" names v0.0.8 "$L1"
refused names_version_leading_zero_exit_2 2 "check-draft: the version '0.0.08' is not x.y.z (digits, no leading zero)" names 0.0.08 "$L1"
USAGE="check-draft: usage: check-draft.sh names|files|draft|asset <arguments> (see the script's head)"
refused names_extra_argument_exit_2 2 "$USAGE" names "$V" "$L1" x
refused no_mode_exit_2 2 "$USAGE"
refused unknown_mode_exit_2 2 "$USAGE" other "$V" "$L1"

# ---- files
D="$T/files"
DMG="Garim-$V-macos-arm64.dmg" ZIP="Garim-$V-macos-arm64.zip"
X="garim-$V-windows-x64-setup.exe" A="garim-$V-windows-arm64-setup.exe"
# make_files <name>...: $D holds exactly each named file, with its own
# bytes, and its .sha256 in the form release.sh writes ("<hex>  <name>" LF).
make_files() {
  local n
  rm -rf "$D"
  mkdir "$D"
  for n; do
    printf 'the bytes of %s\n' "$n" >"$D/$n"
    printf '%s  %s\n' "$(hash_of "$D/$n")" "$n" >"$D/$n.sha256"
  done
}
make_files "$DMG" "$ZIP" "$X" "$A"
hd=$(hash_of "$D/$DMG") hz=$(hash_of "$D/$ZIP") hx=$(hash_of "$D/$X") ha=$(hash_of "$D/$A")
OUT_MAC="sha256 $DMG $hd
sha256 $ZIP $hz"
OUT_X="setup-sha256 $X $hx"
FORM="is not the one line '<64 lower-case hex>  $DMG'"

make_files "$DMG" "$ZIP"
accepted files_release_sh_lines_pass "$OUT_MAC" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP" "$X"
accepted files_two_targets_pass "$OUT_MAC"$'\n'"$OUT_X" files "$D" "$V" "$L2" --built "windows-x64=$hx"
make_files "$DMG" "$ZIP" "$X" "$A"
accepted files_three_targets_pass "$OUT_MAC"$'\n'"$OUT_X"$'\n'"setup-sha256 $A $ha" \
  files "$D" "$V" "$L3" --built "windows-arm64=$ha" --built "windows-x64=$hx"
make_files "$DMG" "$ZIP"
(cd "$D" && shasum -a 256 "$DMG" >"$DMG.sha256")
accepted files_shasum_line_passes "$OUT_MAC" files "$D" "$V" "$L1"

# shellcheck disable=SC2059 # the format is the case under test
# sum_line <printf format>: rewrite the dmg's .sha256 from its hex and name.
sum_line() { make_files "$DMG" "$ZIP"; printf "$1" "$hd" "$DMG" >"$D/$DMG.sha256"; }
sum_line '%s  %s\r\n'
refused files_crlf_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
sum_line '\357\273\277%s  %s\n'
refused files_bom_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
printf '%s  %s\n' "$(tr a-f A-F <<<"$hd")" "$DMG" >"$D/$DMG.sha256"
refused files_upper_hex_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
sum_line '%s %s\n'
refused files_one_space_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
sum_line '%s *%s\n'
refused files_star_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
sum_line '%s  %s\nmore\n'
refused files_second_line_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
sum_line '%s  %s'
refused files_no_final_lf_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
printf '%s  %s\n' "$hd" "$ZIP" >"$D/$DMG.sha256"
refused files_other_name_refused 1 "check-draft: $DMG.sha256 $FORM" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
printf '%s  %s\n' "$hz" "$DMG" >"$D/$DMG.sha256"
refused files_wrong_hex_refused 1 "check-draft: $DMG.sha256 gives $hz; the file's SHA-256 is $hd" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
printf 'x\n' >"$D/notes.txt"
refused files_unexpected_file_refused 1 "check-draft: notes.txt is not expected here" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
printf 'x\n' >"$D/.hidden"
refused files_unexpected_hidden_file_refused 1 "check-draft: .hidden is not expected here" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP" "$X"
rm "$D/$X.sha256"
refused files_exe_without_sha256_refused 1 "check-draft: $X.sha256 is missing" files "$D" "$V" "$L2" --built "windows-x64=$hx"
make_files "$DMG" "$ZIP" "$X"
rm "$D/$X"
refused files_sha256_without_exe_refused 1 "check-draft: $X is missing" files "$D" "$V" "$L2" --built "windows-x64=$hx"
make_files "$X"
accepted files_windows_only_ignores_macos "$OUT_X" files "$D" "$V" "$L2" --windows --built "windows-x64=$hx"
make_files "$DMG" "$ZIP" "$X"
refused_with files_windows_only_refuses_macos_files "check-draft: $DMG is not expected here" \
  files "$D" "$V" "$L2" --windows --built "windows-x64=$hx"
refused files_built_differs_refused 1 "check-draft: $X has the SHA-256 $hx, not the built $hd" \
  files "$D" "$V" "$L2" --built "windows-x64=$hd"
refused files_built_missing_refused 1 "check-draft: no --built for windows-x64" files "$D" "$V" "$L2"
refused files_built_for_unlisted_refused 1 "check-draft: --built names windows-arm64, which the list does not name" \
  files "$D" "$V" "$L2" --built "windows-x64=$hx" --built "windows-arm64=$ha"
upper=$(tr a-f A-F <<<"$hx")
refused files_built_malformed_refused 2 "check-draft: --built 'windows-x64=$upper' is not windows-<arch>=<64 lower-case hex>" \
  files "$D" "$V" "$L2" --built "windows-x64=$upper"
refused files_built_short_exit_2 2 "check-draft: --built 'windows-x64=${hx:1}' is not windows-<arch>=<64 lower-case hex>" \
  files "$D" "$V" "$L2" --built "windows-x64=${hx:1}"
refused files_built_twice_exit_2 2 "check-draft: --built names windows-x64 twice" \
  files "$D" "$V" "$L2" --built "windows-x64=$hx" --built "windows-x64=$hx"
refused files_built_without_value_exit_2 2 "$USAGE" files "$D" "$V" "$L2" --built
refused files_not_a_directory_exit_2 2 "check-draft: $T/absent is not a directory" files "$T/absent" "$V" "$L2"
refused files_bad_version_exit_2 2 "check-draft: the version 'v0.0.8' is not x.y.z (digits, no leading zero)" \
  files "$D" v0.0.8 "$L2" --built "windows-x64=$hx"
make_files "$DMG" "$ZIP"
: >"$D/$DMG"$'\n'"$DMG.sha256"
refused files_name_with_newline_refused 1 "check-draft: a file whose name holds a line feed is not expected here" \
  files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
cp "$D/$DMG" "$T/outside"
rm "$D/$DMG"
ln -s "$T/outside" "$D/$DMG"
refused files_symlink_refused 1 "check-draft: $DMG is a symbolic link" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
# Junk behind the link: a check that read through it would add a second line.
printf 'junk\n' >"$T/outside.sha256"
rm "$D/$DMG.sha256"
ln -s "$T/outside.sha256" "$D/$DMG.sha256"
refused files_sha256_symlink_refused 1 "check-draft: $DMG.sha256 is a symbolic link" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP"
rm "$D/$DMG"
mkdir "$D/$DMG"
refused files_directory_named_like_a_file_is_missing 1 "check-draft: $DMG is missing" files "$D" "$V" "$L1"
make_files "$DMG" "$ZIP" "$X"
printf '%s  %s\n' "$hd" "$X" >"$D/$X.sha256"
refused files_exe_sha256_wrong_hex_refused 1 "check-draft: $X.sha256 gives $hd; the file's SHA-256 is $hx" \
  files "$D" "$V" "$L2" --built "windows-x64=$hx"
refused files_windows_without_windows_target_and_built_is_one_line 2 "check-draft: --windows with a list that names no Windows target" \
  files "$D" "$V" "$L1" --windows --built "windows-x64=$hx"
refused files_windows_without_windows_target_exit_2 2 "check-draft: --windows with a list that names no Windows target" \
  files "$D" "$V" "$L1" --windows

# Ties files_release_sh_lines_pass to the macOS release script: the two lines
# that write the image's and the update file's .sha256 must still be the
# printf form make_files imitates ("<hex>  <name>" LF). Read by lines, a
# trailing CR dropped, leading blanks ignored.
RELEASE_SH="$HERE/../platform/macos/scripts/release.sh"
for want in \
  "printf '%s  %s\\n' \"\$sha256\" \"\$image_name\" >\"\$work/\$sum\" || fail \"\$sum could not be written\"" \
  "printf '%s  %s\\n' \"\$zip_sha256\" \"\$zip_name\" >\"\$work/\$zip_sum\" || fail \"\$zip_sum could not be written\""; do
  found=0
  while IFS= read -r line || [ -n "$line" ]; do
    line=${line%$'\r'}
    line=${line#"${line%%[![:space:]]*}"}
    [ "$line" != "$want" ] || found=1
  done <"$RELEASE_SH"
  if [ "$found" -eq 1 ]; then pass "files_fixture_form_is_release_sh_form: ${want%% >*}"
  else : >"$T/err"; : >"$T/out"; fail "files_fixture_form_is_release_sh_form: no line in $RELEASE_SH is: $want"; fi
done

# The Mac's path: sha256sum hidden, shasum the only hash tool on PATH.
make_files "$DMG" "$ZIP" "$X"
mkdir "$T/bin"
for tool in jq cut wc shasum; do ln -s "$(command -v "$tool")" "$T/bin/$tool"; done
if PATH="$T/bin" command -v sha256sum >/dev/null; then fail "files_with_shasum_only: sha256sum is still on PATH"
else
  RUN_PATH="$T/bin" accepted files_with_shasum_only "$OUT_MAC"$'\n'"$OUT_X" files "$D" "$V" "$L2" --built "windows-x64=$hx"
fi

# ---- draft
# release <draft true|false> <name[=state]>...: one release object shaped as
# GitHub's releases API lists it; a state left out is "uploaded". An
# argument may hold several names, one per line.
release() {
  local draft=$1
  shift
  printf '%s\n' "$@" | jq -R -s --argjson draft "$draft" '{
    tag_name: "v0.0.8", draft: $draft,
    assets: [split("\n")[] | select(. != "") | split("=") | {
      name: .[0], state: (.[1] // "uploaded"), size: 1234,
      digest: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}]}'
}
J="$T/tagged.json"
# tagged <release objects on stdin>: $J is their array.
tagged() { jq -s . >"$J"; }
SIX="$MAC"$'\n'"$X64"
release true "$SIX" | tagged
accepted draft_complete complete draft "$V" "$L2" "$J"
release true "$SIX" garim-update.txt | tagged
accepted draft_complete_with_manifest complete-with-manifest draft "$V" "$L2" "$J"
release true | tagged
accepted draft_empty empty draft "$V" "$L2" "$J"
release true "$MAC" | tagged
accepted draft_one_system_only_is_partial partial draft "$V" "$L2" "$J"
release true "$MAC" "$X" "$X.sha256=new" | tagged
accepted draft_asset_not_uploaded_is_partial partial draft "$V" "$L2" "$J"
release true "$MAC" "$X" | tagged
accepted draft_file_without_its_sha256_is_partial partial draft "$V" "$L2" "$J"
release true "$MAC" "$X.sha256" | tagged
accepted draft_sha256_without_its_file_is_partial partial draft "$V" "$L2" "$J"
release true "$DMG=starter" | tagged
accepted draft_only_asset_not_uploaded_is_partial partial draft "$V" "$L2" "$J"
release true "$SIX" | tagged
accepted draft_three_targets_two_present_is_partial partial draft "$V" "$L3" "$J"
printf '[]\n' >"$J"
refused draft_no_release_refused 1 "check-draft: 0 releases carry the tag, not one" draft "$V" "$L2" "$J"
{ release true "$SIX"; release true; } | tagged
refused draft_two_releases_refused 1 "check-draft: 2 releases carry the tag, not one" draft "$V" "$L2" "$J"
release false "$SIX" | tagged
refused draft_not_a_draft_refused 1 "check-draft: the release is not a draft" draft "$V" "$L2" "$J"
release true "$SIX" notes.txt | tagged
refused draft_extra_asset_refused 1 "check-draft: the draft has an unexpected asset notes.txt" draft "$V" "$L2" "$J"
release true "$SIX" | tagged
refused_with draft_windows_asset_for_macos_list_refused "check-draft: the draft has an unexpected asset $X" draft "$V" "$L1" "$J"
release true "$MAC" "$X.sha256" garim-update.txt | tagged
refused draft_manifest_with_missing_setup_refused 1 "check-draft: the draft has garim-update.txt while its files are not complete" \
  draft "$V" "$L2" "$J"
printf '{"draft": true}\n' >"$J"
refused draft_not_an_array_refused 1 "check-draft: $J is not a JSON array of releases" draft "$V" "$L2" "$J"
printf 'not json\n' >"$J"
refused draft_not_json_refused 1 "check-draft: $J is not a JSON array of releases" draft "$V" "$L2" "$J"
printf '[1]\n' >"$J"
refused draft_array_of_non_objects_refused 1 "check-draft: $J is not a JSON array of releases" draft "$V" "$L2" "$J"
printf '[]\n[]\n' >"$J"
refused draft_two_json_values_refused 1 "check-draft: $J is not a JSON array of releases" draft "$V" "$L2" "$J"
release '"true"' "$SIX" | tagged
refused draft_draft_is_string_refused 1 "check-draft: the release is not a draft" draft "$V" "$L2" "$J"
printf '[{"tag_name": "v0.0.8", "draft": true, "assets": null}]\n' >"$J"
refused draft_assets_null_refused 1 "check-draft: the release has no list of assets" draft "$V" "$L2" "$J"
release true "$SIX" garim-update.txt=starter | tagged
accepted draft_manifest_not_uploaded_is_partial partial draft "$V" "$L2" "$J"
release true "$SIX" | jq '.assets[0] |= del(.state)' | tagged
accepted draft_state_missing_is_partial partial draft "$V" "$L2" "$J"
mkdir "$T/nojq"
for tool in cut wc; do ln -s "$(command -v "$tool")" "$T/nojq/$tool"; done
RUN_PATH="$T/nojq" refused draft_without_jq_exit_2 2 "check-draft: jq is not on PATH" draft "$V" "$L2" "$J"
refused draft_json_missing_exit_2 2 "check-draft: $T/absent.json cannot be read" draft "$V" "$L2" "$T/absent.json"
refused draft_bad_version_exit_2 2 "check-draft: the version '0.0.08' is not x.y.z (digits, no leading zero)" draft 0.0.08 "$L2" "$J"

# ---- asset: what sign-update.yml's check compares, each differing alone.
make_files "$ZIP"
F="$D/$ZIP" SUM="$D/$ZIP.sha256"
size=$(($(wc -c <"$F")))
other=$hd
accepted asset_holds "$ZIP size $size sha256 $hz" asset "$ZIP" "$hz" "$F" "$size" "sha256:$hz" "$SUM"
refused asset_empty_input_refused 1 "check-draft: the input '' is not 64 lower-case hex digits" \
  asset "$ZIP" '' "$F" "$size" "sha256:$hz" "$SUM"
refused asset_upper_input_refused 1 "check-draft: the input '$(tr a-f A-F <<<"$hz")' is not 64 lower-case hex digits" \
  asset "$ZIP" "$(tr a-f A-F <<<"$hz")" "$F" "$size" "sha256:$hz" "$SUM"
refused_with asset_input_differs_refused "check-draft: $ZIP has the SHA-256 $hz, not the input's $other" \
  asset "$ZIP" "$other" "$F" "$size" "sha256:$hz" "$SUM"
tr z y <"$F" >"$T/changed" # the same size, other bytes
refused asset_computed_hash_differs_refused 1 "check-draft: $ZIP has the SHA-256 $(hash_of "$T/changed"), not the input's $hz" \
  asset "$ZIP" "$hz" "$T/changed" "$size" "sha256:$hz" "$SUM"
refused asset_digest_differs_refused 1 "check-draft: GitHub's digest of $ZIP is 'sha256:$other', not sha256:$hz" \
  asset "$ZIP" "$hz" "$F" "$size" "sha256:$other" "$SUM"
refused asset_empty_digest_refused 1 "check-draft: GitHub's digest of $ZIP is '', not sha256:$hz" \
  asset "$ZIP" "$hz" "$F" "$size" '' "$SUM"
printf '%s  %s\n' "$other" "$ZIP" >"$T/other.sha256"
refused asset_sha256_file_differs_refused 1 "check-draft: $T/other.sha256 is not the line '$hz  $ZIP'" \
  asset "$ZIP" "$hz" "$F" "$size" "sha256:$hz" "$T/other.sha256"
printf '%s  %s' "$hz" "$ZIP" >"$T/nolf.sha256"
refused asset_sha256_file_without_lf_refused 1 "check-draft: $T/nolf.sha256 is not the line '$hz  $ZIP'" \
  asset "$ZIP" "$hz" "$F" "$size" "sha256:$hz" "$T/nolf.sha256"
refused asset_size_differs_refused 1 "check-draft: $ZIP has $size bytes; GitHub lists $((size + 1))" \
  asset "$ZIP" "$hz" "$F" "$((size + 1))" "sha256:$hz" "$SUM"
refused asset_file_missing_refused 1 "check-draft: $T/absent cannot be read" \
  asset "$ZIP" "$hz" "$T/absent" "$size" "sha256:$hz" "$SUM"
refused asset_five_arguments_exit_2 2 "$USAGE" asset "$ZIP" "$hz" "$F" "$size" "sha256:$hz"

echo "check-draft tests: $passed passed, $failed failed"
[ "$failed" -eq 0 ]
