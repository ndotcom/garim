#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for notarize.sh with stand-ins for codesign, xcrun and spctl first
# on PATH: nothing is submitted, stapled or assessed, and no keychain is
# read. The stand-ins record their arguments; the codesign one answers a
# -d query with a made-up Developer ID signature, the xcrun one answers a
# submission with the id in $stub_id and the status in $STUB_STATUS (or with
# no id, or nothing, by $stub_result), and spctl answers as an assessment of
# a notarised file unless $stub_spctl and $stub_spctl_status say otherwise.
#
# usage: scripts/tests/notarize-test.sh     (macOS)
# Prints "ok" or "FAIL" per case; exits 1 if any case failed.

set -euo pipefail

scripts=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/notarize-test.XXXXXX")" && pwd -P)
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

stubs=$tmp/stubs
mkdir -p "$stubs" "$tmp/ntmp" "$tmp/app/Garim.app/Contents"
for program in codesign xcrun spctl; do
    cat >"$stubs/$program" <<'EOF'
#!/bin/bash
# notarize-test.sh's stand-in: records its arguments and changes nothing.
{ printf '%s' "${0##*/}"; printf ' %q' "$@"; echo; } >>"$STUB_LOG"
case "${0##*/} $1 $2" in
"codesign -d --verbose=2")
    echo "Authority=Developer ID Application: Example Name (ABCDE12345)" >&2
    echo "TeamIdentifier=ABCDE12345" >&2
    ;;
"xcrun notarytool submit")
    echo "Submission ID received: $STUB_ID" >&2
    case $STUB_RESULT in
    plist) printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>id</key><string>%s</string><key>status</key><string>%s</string></dict></plist>\n' "$STUB_ID" "$STUB_STATUS" ;;
    no-id) printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>message</key><string>upload %s failed</string></dict></plist>\n' "$STUB_ID" ;;
    esac
    ;;
"xcrun notarytool log") echo "fixture log of $STUB_ID for Developer ID Application: Example Name (ABCDE12345)" ;;
"xcrun stapler staple" | "xcrun stapler validate") ;;
"spctl -a -vv")
    if [[ -n $STUB_SPCTL ]]; then
        printf '%s\n' "$STUB_SPCTL" >&2
    else
        printf '%s: accepted\nsource=Notarized Developer ID\norigin=Developer ID Application: Example Name (ABCDE12345)\n' "${!#}" >&2
    fi
    exit "$STUB_SPCTL_STATUS"
    ;;
*) exit 1 ;;
esac
EOF
    chmod +x "$stubs/$program"
done
printf 'image\n' >"$tmp/Garim.dmg"
ln -s "$tmp/Garim.dmg" "$tmp/link.dmg"

printf 'keychain\n' >"$tmp/signing.keychain-db"
keychain=$tmp/signing.keychain-db

# What the stand-ins answer; notarize sets them back after each run.
# $run_in is the directory notarize.sh runs in.
stub_defaults() {
    stub_id=fixture-id stub_result=plist stub_spctl="" stub_spctl_status=0 run_in=$tmp
}
stub_defaults

# notarize <status> <target> [argument...]: notarize.sh <target> fixture-notary
# [argument...]; $status, $out and $transcript (temporary paths as <TMP> and
# <NTMP>).
notarize() {
    local log=$tmp/stub.log notary_status=$1 target=$2
    shift 2
    : >"$log"
    status=0
    out=$(cd "$run_in" && PATH="$stubs:$PATH" STUB_LOG=$log STUB_STATUS=$notary_status STUB_ID=$stub_id \
        STUB_RESULT=$stub_result STUB_SPCTL=$stub_spctl STUB_SPCTL_STATUS=$stub_spctl_status \
        TMPDIR=$tmp/ntmp "$scripts/notarize.sh" "$target" fixture-notary ${1+"$@"} 2>&1) || status=$?
    transcript=$(sed -e "s#$tmp/ntmp/garim-notarize\.[A-Za-z0-9]*#<NTMP>#g" -e "s#$tmp#<TMP>#g" "$log")
    stub_defaults
}

notarize Accepted "$tmp/Garim.dmg"
want="codesign -d --verbose=2 <TMP>/Garim.dmg
xcrun notarytool submit <TMP>/Garim.dmg --keychain-profile fixture-notary --wait --timeout 30m --output-format plist
xcrun stapler staple <TMP>/Garim.dmg
xcrun stapler validate <TMP>/Garim.dmg
spctl -a -vv -t open --context context:primary-signature <TMP>/Garim.dmg"
ok=0
[[ $status == 0 && $transcript == "$want" && $out == *"submission <SUBMISSION>: Accepted"* ]] && ok=1
report an_accepted_disk_image_is_submitted_as_it_is_stapled_and_checked $ok "status $status: $transcript"

notarize Invalid "$tmp/Garim.dmg"
ok=0
[[ $status == 1 && $transcript == *"xcrun notarytool log fixture-id --keychain-profile fixture-notary"* &&
    $transcript != *stapler* && $transcript != *spctl* && $out == *"fixture log of fixture-id for <NAME>"* &&
    $out != *ABCDE12345* ]] && ok=1
report a_disk_image_not_accepted_has_its_log_fetched_and_is_not_stapled $ok "status $status: $out"

ok=1
for target in "$tmp/link.dmg" "$tmp/missing.dmg"; do
    notarize Accepted "$target"
    [[ $status == 1 && -z $transcript && $out == *"not a regular file"* ]] || ok=0
done
report a_disk_image_that_is_a_link_or_missing_is_refused_before_submitting $ok "status $status: $out"

mkdir "$tmp/directory.dmg"
notarize Accepted "$tmp/directory.dmg"
ok=0
[[ $status == 1 && -z $transcript && $out == *"not a regular file"* ]] && ok=1
report a_disk_image_path_that_is_a_directory_is_refused $ok "status $status: $out"

notarize Accepted "$tmp/app/Garim.app"
ok=0
[[ $status == 0 && $transcript == *"xcrun notarytool submit <NTMP>/Garim.zip "* &&
    $transcript == *"spctl -a -vv -t exec <TMP>/app/Garim.app" ]] && ok=1
report an_app_is_still_submitted_zipped_and_assessed_as_run $ok "status $status: $transcript"

# Without --keychain every command is the one notarize.sh has always run, but
# for the bound on the wait.
notarize Invalid "$tmp/Garim.dmg"
want_rejected="codesign -d --verbose=2 <TMP>/Garim.dmg
xcrun notarytool submit <TMP>/Garim.dmg --keychain-profile fixture-notary --wait --timeout 30m --output-format plist
xcrun notarytool log fixture-id --keychain-profile fixture-notary"
ok=0
[[ $status == 1 && $transcript == "$want_rejected" ]] && ok=1
notarize Accepted "$tmp/Garim.dmg"
[[ $status == 0 && $transcript == "$want" ]] || ok=0
report without_a_keychain_the_commands_are_todays $ok "status $status: $transcript"

ok=0
[[ $(grep '^xcrun notarytool submit' <<<"$transcript") == *" --wait --timeout 30m "* ]] && ok=1
report a_wait_has_its_time_limit $ok "$transcript"

notarize "In Progress" "$tmp/Garim.dmg"
ok=0
[[ $status == 1 && $out == *"notarisation was not accepted (status: In Progress)"* && $transcript != *stapler* ]] && ok=1
stub_result=empty
notarize Accepted "$tmp/Garim.dmg"
[[ $status == 1 && $out == *"no result from the notary service: the submission did not start, or its wait ended without one"* &&
    $transcript != *stapler* ]] || ok=0
report a_wait_that_ran_out_fails $ok "status $status: $out"

# A mixed-case identifier on stderr and in the log, lower case in the result.
uuid=3f2a9c1e-7b4d-4e8a-9c0f-1a2b3c4d5e6f
mixed=3F2a9C1e-7B4d-4E8a-9C0f-1A2b3C4d5E6f
ok=1
for result in Accepted Invalid no-id; do
    stub_id=$mixed
    [[ $result == no-id ]] && stub_result=no-id
    notarize "$result" "$tmp/Garim.dmg"
    [[ $out == *"<SUBMISSION>"* && $(tr '[:upper:]' '[:lower:]' <<<"$out") != *"$uuid"* ]] || ok=0
    [[ $result != Accepted || $out == *"submission <SUBMISSION>: Accepted"* ]] || ok=0
done
report the_submission_id_is_not_printed $ok "status $status: $out"

ok=1
for answer in "assessments disabled" "$tmp/Garim.dmg: accepted
source=Developer ID" "$tmp/Garim.dmg: accepted
source=Notarized Developer ID (expired)"; do
    stub_spctl=$answer
    notarize Accepted "$tmp/Garim.dmg"
    [[ $status == 1 && $out == *"the assessment did not say Notarized Developer ID"* ]] || ok=0
done
report an_assessment_without_its_source_fails $ok "status $status: $out"

stub_spctl_status=3
notarize Accepted "$tmp/Garim.dmg"
ok=0
[[ $status == 1 && $out == *"spctl assessment failed"* ]] && ok=1
report a_failed_assessment_fails_as_before $ok "status $status: $out"

notarize Accepted "$tmp/Garim.dmg"
ok=0
[[ $status == 0 && $out == *"origin=<NAME>"* && $out != *"Example Name"* && $out != *ABCDE12345* ]] && ok=1
report the_assessment_is_still_redacted $ok "status $status: $out"

# Only the notary service's two commands take the keychain.
notarize Invalid "$tmp/Garim.dmg" --keychain "$keychain"
rejected=$transcript
ok=0
[[ $status == 1 && $rejected != *stapler* ]] && ok=1
notarize Accepted "$tmp/Garim.dmg" --keychain "$keychain"
[[ $status == 0 &&
    $(grep '^xcrun notarytool submit' <<<"$transcript") == *"--keychain-profile fixture-notary --keychain <TMP>/signing.keychain-db --wait "* &&
    $(grep '^xcrun notarytool log' <<<"$rejected") == *"--keychain-profile fixture-notary --keychain <TMP>/signing.keychain-db" ]] || ok=0
! grep -v '^xcrun notarytool' <<<"$transcript"$'\n'"$rejected" | grep -q -e '--keychain ' || ok=0
report a_keychain_is_passed_to_submit_and_log $ok "$transcript $rejected"

# Refused with exit 64 before anything is run, whatever the target.
ok=1
for arguments in "--keychain" "--keychain $keychain extra" "--profile $keychain" "--keychain signing.keychain-db" \
    "--keychain $tmp/missing.keychain-db" "--keychain $tmp/ntmp"; do
    # shellcheck disable=SC2086 # the words are split on purpose
    notarize Accepted "$tmp/Garim.dmg" $arguments
    [[ $status == 64 && -z $transcript ]] || ok=0
done
# A relative name is refused as such even where a regular file of that name
# lies in the directory notarize.sh runs in.
mkdir "$tmp/relative"
printf 'keychain\n' >"$tmp/relative/signing.keychain-db"
run_in=$tmp/relative
notarize Accepted "$tmp/Garim.dmg" --keychain signing.keychain-db
[[ $status == 64 && -z $transcript && $out == *"--keychain: not an absolute path: signing.keychain-db"* ]] || ok=0
notarize Accepted "$tmp/missing.dmg" --keychain "$tmp/ntmp"
[[ $status == 64 && $out == *"--keychain: not a regular file: $tmp/ntmp"* ]] || ok=0
report a_wrong_argument_list_or_keychain_is_refused $ok "status $status: $out"

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
