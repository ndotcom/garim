#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for lib-update-entry.sh on fixture plists and trees, with a stand-in
# codesign first on PATH (it records its arguments, prints the identity's
# name as the real one does, and fails when asked). The fixture team, name
# and identity are made up; nothing is signed and no keychain is read.
#
# Runs without errexit: a function under test that returns 1 is a result,
# not the end of the run. Each failing case is also run under release.sh's
# options (set -Eeuo pipefail with an ERR trap), called on the left of ||.
#
# usage: scripts/tests/lib-update-entry-test.sh     (macOS)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -u

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/lib-update-entry-test.XXXXXX")" && pwd -P)
cleanup() {
    local final=$?
    rm -r "$tmp" || true
    exit "$final"
}
trap cleanup EXIT

failures=0
# report <case> <ok 0|1> [detail]
report() {
    if (($2)); then
        echo "ok   $1"
    else
        echo "FAIL $1${3:+ ($3)}"
        failures=$((failures + 1))
    fi
}

team=ABCDE12345
# shellcheck disable=SC2034 # read by redact (lib-identity.sh)
name="Developer ID Application: Example Name ($team)"
# shellcheck disable=SC2034 # read by redact (lib-identity.sh)
identity=0123456789ABCDEF0123456789ABCDEF01234567
# shellcheck source=../lib-identity.sh disable=SC1091
source "$scripts/lib-identity.sh"
# shellcheck source=../lib-update-entry.sh disable=SC1091
source "$scripts/lib-update-entry.sh"

mkdir "$tmp/stubs"
cat >"$tmp/stubs/codesign" <<'EOF'
#!/bin/bash
# lib-update-entry-test.sh's stand-in for codesign.
printf '%s\n' "$@" >"$STUB_CODESIGN_ARGS"
echo "${!#}: valid on disk, Developer ID Application: Example Name ($STUB_TEAM)" >&2
[[ -z ${STUB_CODESIGN_FAILS:-} ]] || { echo "${!#}: test-requirement failed for $STUB_TEAM" >&2; exit 3; }
EOF
chmod +x "$tmp/stubs/codesign"
PATH=$tmp/stubs:$PATH
# The two globals the library sets, empty until it does.
developer_team_entry="" update_requirement=""
export STUB_CODESIGN_ARGS=$tmp/codesign-args STUB_TEAM=$team

# app <dir> [plutil insert arguments...]: <dir>/Garim.app with an Info.plist,
# the key inserted with the given type and value when any is given.
app() {
    mkdir -p "$1/Garim.app/Contents"
    plutil -create xml1 "$1/Garim.app/Contents/Info.plist"
    plutil -insert CFBundleIdentifier -string me.netwalk.other "$1/Garim.app/Contents/Info.plist"
    [[ $# -lt 2 ]] || plutil -insert GarimDeveloperTeam "${@:2}" "$1/Garim.app/Contents/Info.plist"
}

# call <function> [arguments...]: $status and $output (stdout and stderr) of
# the call in this shell (so that the globals it sets stay), without errexit.
call() {
    status=0
    "$@" >"$tmp/call-output" 2>&1 || status=$?
    output=$(<"$tmp/call-output")
}
# strict <function> [arguments...]: the same call under release.sh's options
# and its ERR trap, on the left of ||; $strict_status, and $strict_output,
# which holds "ERR TRAP FIRED" if the trap ran in the shell of the call. As in
# release.sh, the trap inherited by a command substitution only ends that
# subshell, quietly.
strict() {
    strict_status=0
    strict_output=$(
        set -Eeuo pipefail
        base=$BASH_SUBSHELL
        trap '[[ $BASH_SUBSHELL -gt $base ]] || echo "ERR TRAP FIRED"; exit 1' ERR
        "$@" 2>&1 || exit $?
    ) || strict_status=$?
}
# fails_both_ways <function> [arguments...]: returns 1 with exactly one line
# beginning "update entry: " in a plain shell and under release.sh's options,
# without the trap firing; $output is the plain call's.
fails_both_ways() {
    call "$@"
    strict "$@"
    [[ $status == 1 && $strict_status == 1 && $strict_output != *"ERR TRAP FIRED"* &&
        $(grep -c '^update entry: ' <<<"$output") == 1 && $output != *"$team"* ]]
}

# ---- write -------------------------------------------------------------------

app "$tmp/write"
plist=$tmp/write/Garim.app/Contents/Info.plist
call write_developer_team "$plist"
ok=0
[[ $status == 0 && $(plutil -extract GarimDeveloperTeam raw -o - "$plist") == "$team" ]] && ok=1
before=$(shasum -a 256 <"$plist")
fails_both_ways write_developer_team "$plist" && [[ $(shasum -a 256 <"$plist") == "$before" &&
    $output == *"update entry: GarimDeveloperTeam could not be written into $plist (is it already there?)" ]] || ok=0
report writing_the_team_twice_fails_and_changes_nothing $ok "$output"

ok=0
fails_both_ways write_developer_team "$tmp/no-such/Info.plist" && ok=1
report a_missing_plist_fails_the_write $ok "$output"

app "$tmp/space dir"
call write_developer_team "$tmp/space dir/Garim.app/Contents/Info.plist"
ok=0
[[ $status == 0 ]] && call read_developer_team "$tmp/space dir/Garim.app" &&
    [[ $status == 0 && $developer_team_entry == "$team" ]] && ok=1
report a_plist_path_with_a_space $ok "$output"

# ---- read --------------------------------------------------------------------

ok=1
i=0
for form in '-integer 5' '-string ""' '-string abcde12345' '-string ABCDE123456' "-string \$'ABCDE12345\n'" \
    '-string " ABCDE1234"' '-array' '-dictionary' '-data QUJDREUxMjM0NQ=='; do
    i=$((i + 1))
    eval "app \"$tmp/malformed-$i\" $form"
    read_developer_team "$tmp/malformed-$i/Garim.app" >/dev/null 2>&1 && { ok=0; echo "     | accepted: $form"; }
    # shellcheck disable=SC2015 # the block runs when either test fails, as meant
    fails_both_ways read_developer_team "$tmp/malformed-$i/Garim.app" &&
        [[ $output == "update entry: GarimDeveloperTeam in $tmp/malformed-$i/Garim.app/Contents/Info.plist is not one string of ten characters A-Z and 0-9" ]] ||
        { ok=0; echo "     | $form: $output"; }
done
app "$tmp/absent"
fails_both_ways read_developer_team "$tmp/absent/Garim.app" &&
    [[ $output == "update entry: $tmp/absent/Garim.app/Contents/Info.plist has no GarimDeveloperTeam" ]] || ok=0
report each_malformed_entry_fails_the_read $ok "$output"

app "$tmp/other" -string ZYXWV98765
ok=0
fails_both_ways developer_team_is_the_signing_team "$tmp/other/Garim.app" &&
    [[ $output == "update entry: GarimDeveloperTeam in $tmp/other/Garim.app/Contents/Info.plist is not the team of the signing identity" &&
        $output != *ZYXWV98765* ]] && ok=1
fails_both_ways update_app_satisfies "$tmp/other/Garim.app" "the fixture app" || ok=0
report an_entry_that_differs_from_the_team_is_refused_without_naming_either $ok "$output"

# ---- the requirement ---------------------------------------------------------

developer_team_entry=QWERT67890
build_update_requirement
ok=0
[[ $update_requirement == '=identifier "me.netwalk.garim" and anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] and certificate leaf[field.1.2.840.113635.100.6.1.13] and certificate leaf[subject.OU] = "QWERT67890" and notarized' ]] &&
    ok=1
report the_requirement_is_the_written_text $ok "$update_requirement"

# The fixture app's own identifier is me.netwalk.other.
app "$tmp/good" -string "$team"
rm -f "$STUB_CODESIGN_ARGS"
call update_app_satisfies "$tmp/good/Garim.app" "the fixture app"
ok=0
[[ $status == 0 && $(grep -c '^--test-requirement=' "$STUB_CODESIGN_ARGS") == 1 &&
    $(<"$STUB_CODESIGN_ARGS") == *'--test-requirement==identifier "me.netwalk.garim" and '* &&
    $(<"$STUB_CODESIGN_ARGS") != *me.netwalk.other* ]] && ok=1
report the_requirement_names_the_fixed_identifier_whatever_the_apps_own_is $ok "$output"

# The entry is the team, which redact masks: the judged value and the
# requirement hold the team itself, and nothing printed does.
ok=0
[[ $status == 0 && $developer_team_entry == "$team" &&
    $(<"$STUB_CODESIGN_ARGS") == *"leaf[subject.OU] = \"$team\" and notarized"* &&
    $output == *"valid on disk, <NAME>"* && $output != *"$team"* &&
    $output == *$'\n'"the fixture app names the signing team and satisfies the update requirement" ]] && ok=1
report an_entry_equal_to_the_masked_team_reads_and_builds_the_real_value $ok "$output"

export STUB_CODESIGN_FAILS=1
ok=0
fails_both_ways update_app_satisfies "$tmp/good/Garim.app" "the fixture app" &&
    [[ $output == *"test-requirement failed for <TEAM>"* &&
        $output == *"update entry: the fixture app does not satisfy the update requirement" &&
        $output != *"satisfies the update requirement"* ]] && ok=1
report a_failing_codesign_fails_the_check $ok "$output"
unset STUB_CODESIGN_FAILS

# Each failing case above ran in a plain shell and under release.sh's options
# (fails_both_ways); here the successful calls under those options.
ok=0
strict write_developer_team "$tmp/no-such/Info.plist"
s1=$strict_status
strict update_app_satisfies "$tmp/good/Garim.app" "the fixture app"
[[ $s1 == 1 && $strict_status == 0 && $strict_output != *"ERR TRAP FIRED"* ]] && ok=1
report the_functions_work_without_errexit_and_under_release_shs_options $ok "$strict_output"

# ---- quarantine --------------------------------------------------------------

quarantine='0081;00000000;Safari;'
mkdir -p "$tmp/q-file/a/b" "$tmp/q-link/a" "$tmp/q-other/a" "$tmp/q-none/a"
echo x >"$tmp/q-file/a/b/f"
xattr -w com.apple.quarantine "$quarantine" "$tmp/q-file/a/b/f"
ok=0
fails_both_ways carries_no_quarantine "$tmp/q-file" &&
    [[ $output == "update entry: $tmp/q-file carries com.apple.quarantine" ]] && ok=1
report quarantine_on_a_file_is_found $ok "$output"

# The link points at a file without the attribute; only its own node has it.
echo x >"$tmp/q-link/a/target"
ln -s target "$tmp/q-link/a/link"
xattr -ws com.apple.quarantine "$quarantine" "$tmp/q-link/a/link"
ok=0
! xattr -p com.apple.quarantine "$tmp/q-link/a/target" >/dev/null 2>&1 && fails_both_ways carries_no_quarantine "$tmp/q-link" && ok=1
report quarantine_on_a_links_own_node_is_found $ok "$output"

echo x >"$tmp/q-other/a/f"
xattr -w com.example.x value "$tmp/q-other/a/f"
call carries_no_quarantine "$tmp/q-other"
ok=0
[[ $status == 0 && -z $output ]] && ok=1
report another_attribute_is_not_quarantine $ok "$output"

echo x >"$tmp/q-none/a/f"
call carries_no_quarantine "$tmp/q-none"
ok=0
[[ $status == 0 && -z $output ]] && ok=1
fails_both_ways carries_no_quarantine "$tmp/q-missing" &&
    [[ $output == "update entry: the extended attributes of $tmp/q-missing could not be read" ]] || ok=0
report a_tree_without_attributes_passes $ok "$output"

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
