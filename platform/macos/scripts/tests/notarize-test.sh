#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Tests for notarize.sh with stand-ins for codesign, xcrun and spctl first
# on PATH: nothing is submitted, stapled or assessed, and no keychain is
# read. The stand-ins record their arguments; the codesign one answers a
# -d query with a made-up Developer ID signature, the xcrun one answers a
# submission with the status in $STUB_STATUS.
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
    printf '<?xml version="1.0" encoding="UTF-8"?>\n<plist version="1.0"><dict><key>id</key><string>fixture-id</string><key>status</key><string>%s</string></dict></plist>\n' "$STUB_STATUS"
    ;;
"xcrun notarytool log") echo "fixture log for Developer ID Application: Example Name (ABCDE12345)" ;;
"xcrun stapler staple" | "xcrun stapler validate" | "spctl -a -vv") ;;
*) exit 1 ;;
esac
EOF
    chmod +x "$stubs/$program"
done
printf 'image\n' >"$tmp/Garim.dmg"
ln -s "$tmp/Garim.dmg" "$tmp/link.dmg"

# notarize <status> <target>: $status, $out and $transcript (temporary paths
# as <TMP> and <NTMP>).
notarize() {
    local log=$tmp/stub.log
    : >"$log"
    status=0
    out=$(PATH="$stubs:$PATH" STUB_LOG=$log STUB_STATUS=$1 TMPDIR=$tmp/ntmp \
        "$scripts/notarize.sh" "$2" fixture-notary 2>&1) || status=$?
    transcript=$(sed -e "s#$tmp/ntmp/garim-notarize\.[A-Za-z0-9]*#<NTMP>#g" -e "s#$tmp#<TMP>#g" "$log")
}

notarize Accepted "$tmp/Garim.dmg"
want="codesign -d --verbose=2 <TMP>/Garim.dmg
xcrun notarytool submit <TMP>/Garim.dmg --keychain-profile fixture-notary --wait --output-format plist
xcrun stapler staple <TMP>/Garim.dmg
xcrun stapler validate <TMP>/Garim.dmg
spctl -a -vv -t open --context context:primary-signature <TMP>/Garim.dmg"
ok=0
[[ $status == 0 && $transcript == "$want" && $out == *"submission fixture-id: Accepted"* ]] && ok=1
report an_accepted_disk_image_is_submitted_as_it_is_stapled_and_checked $ok "status $status: $transcript"

notarize Invalid "$tmp/Garim.dmg"
ok=0
[[ $status == 1 && $transcript == *"xcrun notarytool log fixture-id --keychain-profile fixture-notary"* &&
    $transcript != *stapler* && $transcript != *spctl* && $out == *"fixture log for <NAME>"* &&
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

if ((failures)); then
    echo "$failures case(s) failed"
    exit 1
fi
echo "all cases passed"
